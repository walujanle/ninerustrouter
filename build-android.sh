#!/usr/bin/env bash
#
# ninerustrouter production build for Android aarch64 (Termux).
#
# Two modes, chosen automatically:
#
#   native  - run inside Termux on an aarch64 device. rustc, clang and the
#             bionic sysroot are already there (`pkg install rust clang
#             ndk-sysroot binutils`), so the android target is the host's own
#             architecture and nothing is cross-compiled.
#   cross   - run on a desktop Linux/macOS host. Needs the Android NDK; the
#             script finds it or takes ANDROID_NDK_HOME.
#
# TLS note: the rustls backend is aws-lc-sys. For `aarch64-linux-android` it
# uses its pre-generated bindings and the `cc` builder (builder/main.rs), so it
# needs a C compiler only - no cmake, no bindgen, no Go. That is what makes a
# native Termux build possible.
#
# Memory: the workspace release profile uses codegen-units = 1 and thin LTO.
# Codegen is rustc's only default parallelism, so codegen-units = 1 already
# keeps one rustc small; the peak comes from how many crates build at once and
# from the LTO merge. A phone will OOM-kill a default build. This script sizes
# the job count to the memory actually free and drops LTO when memory is tight.
# The bundled C in aws-lc-sys, libsqlite3-sys and zstd-sys compiles one file at
# a time (cc-rs has no `parallel` feature enabled), so it adds little.
#
# Output: ninerustrouter-binary/ninerustrouter-linux-android-aarch64
#
#   ./build-android.sh                 auto-size jobs to available RAM
#   ./build-android.sh --low-mem       force the low-memory profile and -j1
#   ./build-android.sh --jobs 2        cap parallelism explicitly
#   ./build-android.sh --release-name  also emit the CI asset tarball with version
#   ./build-android.sh --no-frontend   reuse an existing web/dist (backend only)
#   ./build-android.sh --self-test     run the sizing self-check and exit
#
# Knobs: NINERUSTROUTER_MEM_PER_JOB_MB (default 1800), NINERUSTROUTER_MEM_RESERVE_MB
# (default 1024), ANDROID_API_LEVEL (default 24), ANDROID_NDK_HOME.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WEB="$ROOT/web"
OUT="$ROOT/ninerustrouter-binary"
TARGET_TRIPLE="aarch64-linux-android"
# cc-rs' per-target environment names accept only [A-Za-z0-9_], so the triple's
# hyphens become underscores. Keep the two spellings in step.
TARGET_ENV_SUFFIX="${TARGET_TRIPLE//-/_}"

PER_JOB_MB="${NINERUSTROUTER_MEM_PER_JOB_MB:-1800}"
RESERVE_MB="${NINERUSTROUTER_MEM_RESERVE_MB:-1024}"
API_LEVEL="${ANDROID_API_LEVEL:-24}"

LOW_MEM=0
JOBS=""
BUILD_FRONTEND=1
RELEASE_NAME=0
SELF_TEST=0

# ─── memory sizing (pure, so it can be self-tested) ───────────────────────

compute_jobs() { # <available_mb> <cpus> <per_job_mb> <reserve_mb>
	awk -v avail="$1" -v cpus="$2" -v per="$3" -v reserve="$4" 'BEGIN {
		budget = avail - reserve
		if (budget < per) { print 1; exit }
		jobs = int(budget / per)
		if (jobs > cpus) jobs = cpus
		if (jobs < 1) jobs = 1
		print jobs
	}'
}

mem_available_mb() {
	if [ -r /proc/meminfo ]; then
		awk '/^MemAvailable:/ { a = $2 } /^MemTotal:/ { t = $2 }
			END { if (a > 0) print int(a / 1024); else print int(t / 1024) }' /proc/meminfo
	elif command -v sysctl >/dev/null 2>&1; then
		local bytes
		bytes="$(sysctl -n hw.memsize 2>/dev/null || echo 0)"
		[ "$bytes" -gt 0 ] && echo $((bytes / 1024 / 1024)) || echo 0
	else
		echo 0
	fi
}

cpu_count() {
	if command -v nproc >/dev/null 2>&1; then
		nproc
	elif command -v sysctl >/dev/null 2>&1; then
		sysctl -n hw.ncpu 2>/dev/null || echo 1
	else
		echo 1
	fi
}

# Termux sets `uname -o` to Android; a plain Linux host reports GNU/Linux.
is_termux() {
	case "$(uname -o 2>/dev/null || true)" in
	Android) return 0 ;;
	esac
	case "${PREFIX:-}" in
	*com.termux*) return 0 ;;
	esac
	[ -d /data/data/com.termux ]
}

# The NDK toolchain dir for this host, or empty.
find_ndk() {
	local candidates=()
	if [ -n "${ANDROID_NDK_HOME:-}" ]; then candidates+=("$ANDROID_NDK_HOME"); fi
	if [ -n "${ANDROID_NDK_ROOT:-}" ]; then candidates+=("$ANDROID_NDK_ROOT"); fi
	if [ -n "${ANDROID_HOME:-}" ]; then candidates+=("$ANDROID_HOME/ndk"); fi
	if [ -n "${ANDROID_SDK_ROOT:-}" ]; then candidates+=("$ANDROID_SDK_ROOT/ndk"); fi
	candidates+=("$HOME/Android/Sdk/ndk" "/opt/android-ndk" "/usr/local/lib/android/sdk/ndk")

	local cand latest=""
	for cand in "${candidates[@]}"; do
		[ -d "$cand" ] || continue
		if [ -d "$cand/toolchains/llvm/prebuilt" ]; then
			echo "$cand" # ANDROID_NDK_HOME points at the NDK itself
			return
		fi
		# An SDK `ndk/` dir holds one versioned subdir; take the last.
		for sub in "$cand"/*/; do
			[ -d "$sub/toolchains/llvm/prebuilt" ] && latest="${sub%/}"
		done
	done
	if [ -n "$latest" ]; then echo "$latest"; fi
}

ndk_host_tag() {
	case "$(uname -s)" in
	Linux) echo "linux-x86_64" ;;
	Darwin) echo "darwin-x86_64" ;;
	*) echo "linux-x86_64" ;;
	esac
}

# ─── self-test ────────────────────────────────────────────────────────────

if [ "${1:-}" = "--self-test" ]; then
	fail=0
	check() {
		if [ "$2" != "$3" ]; then
			echo "FAIL: $1 (expected $2, got $3)"
			fail=1
		fi
	}
	check "roomy" 8 "$(compute_jobs 16384 16 1800 1024)"
	check "cpu-bound" 2 "$(compute_jobs 5120 64 1800 1024)"
	check "tight" 1 "$(compute_jobs 2048 8 1800 1024)"
	check "negative" 1 "$(compute_jobs 512 8 1800 1024)"
	# A phone with 6 GB total, ~2.5 GB free, 8 cores -> 1 job.
	check "phone" 1 "$(compute_jobs 2560 8 1800 1024)"
	# The per-target env names must be settable. A hyphen is not a legal shell
	# identifier, so `export "CC_$TARGET_TRIPLE=..."` aborts the whole script
	# under `set -e`; the suffix has to be all underscores.
	for name in "CC_${TARGET_ENV_SUFFIX}" "AR_${TARGET_ENV_SUFFIX}"; do
		if ! (export "$name=x") 2>/dev/null; then
			echo "FAIL: $name is not a valid environment identifier"
			fail=1
		fi
	done
	check "target suffix" "aarch64_linux_android" "$TARGET_ENV_SUFFIX"
	if [ "$fail" -ne 0 ]; then
		echo "self-test failed"
		exit 1
	fi
	echo "self-test ok"
	exit 0
fi

# ─── args ─────────────────────────────────────────────────────────────────

while [ $# -gt 0 ]; do
	case "$1" in
	-l | --low-mem) LOW_MEM=1 ;;
	-j | --jobs)
		shift
		JOBS="${1:-}"
		[ -n "$JOBS" ] || { echo "[ERROR] --jobs needs a number"; exit 1; }
		;;
	--release-name) RELEASE_NAME=1 ;;
	--no-frontend) BUILD_FRONTEND=0 ;;
	-h | --help)
		sed -n '2,38p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
		exit 0
		;;
	*)
		echo "[ERROR] unknown option: $1"
		exit 1
		;;
	esac
	shift
done

need() {
	command -v "$1" >/dev/null 2>&1 || {
		echo "[ERROR] $1 not found on PATH."
		[ -n "${2:-}" ] && echo "        $2"
		exit 1
	}
}
need cargo
need node "Install a Vite-compatible Node.js version (pkg install nodejs-lts)."
need npm "Install a Vite-compatible Node.js version (pkg install nodejs-lts)."

echo "============================================================"
echo " ninerustrouter production build - Android aarch64 (Termux)"
echo "============================================================"

# ─── toolchain selection ──────────────────────────────────────────────────

if is_termux; then
	echo " mode:     native Termux"
	# The host is already aarch64 bionic, so clang from Termux's toolchain is
	# the right compiler; ndk-sysroot supplies the headers and stub libs.
	need clang "pkg install clang"
	# cc-rs (aws-lc-sys, libsqlite3-sys, zstd-sys) passes a bare
	# `--target=aarch64-linux-android`, with no API level, and Termux's patched
	# ndk-sysroot <sys/cdefs.h> hard-errors on a triple that carries none:
	#   #if !defined(__ANDROID_MIN_SDK_VERSION__)
	#   #error Unversioned target triples are not supported!
	# clang defines that macro only for a versioned triple, so bare `clang`
	# never gets past the first probe. The same `clang` package ships
	# `aarch64-linux-android-clang`: a wrapper that injects
	# `--target=aarch64-linux-android$API`. Pointing CC at it is the whole fix
	# - cc-rs sees "android" in the program name and skips adding its own
	# --target, so the versioned one survives. The NDK branch below gets the
	# same for free from its `aarch64-linux-android24-clang` name.
	TERMUX_CC_WRAPPER="${PREFIX:-/data/data/com.termux/files/usr}/bin/$TARGET_TRIPLE-clang"
	CC_BIN="${CC:-$TERMUX_CC_WRAPPER}"
	# `CC` may be a path or a bare name; the wrapper is always a path.
	if [ ! -x "$CC_BIN" ] && ! command -v "$CC_BIN" >/dev/null 2>&1; then
		echo "[ERROR] compiler not found: $CC_BIN"
		echo "        pkg install clang"
		exit 1
	fi
	AR_BIN="${AR:-llvm-ar}"
	if ! command -v "$AR_BIN" >/dev/null 2>&1; then
		AR_BIN="$(command -v ar || true)"
	fi
	[ -n "$AR_BIN" ] || {
		echo "[ERROR] no archiver found."
		echo "        pkg install binutils"
		exit 1
	}
	if [ ! -d "${PREFIX:-}/include" ] && [ ! -d /data/data/com.termux/files/usr/include ]; then
		echo " warning:  ndk-sysroot headers not found; if the C build fails, run:"
		echo "             pkg install ndk-sysroot binutils"
	fi
else
	echo " mode:     cross (host $(uname -s) $(uname -m))"
	NDK="$(find_ndk)"
	if [ -z "$NDK" ]; then
		echo "[ERROR] Android NDK not found."
		echo "        Set ANDROID_NDK_HOME to the NDK path, or install one, e.g."
		echo "          sdkmanager 'ndk;27.2.12479018'"
		exit 1
	fi
	BIN_DIR="$NDK/toolchains/llvm/prebuilt/$(ndk_host_tag)/bin"
	[ -d "$BIN_DIR" ] || { echo "[ERROR] NDK toolchain missing: $BIN_DIR"; exit 1; }
	CC_BIN="$BIN_DIR/aarch64-linux-android${API_LEVEL}-clang"
	AR_BIN="$BIN_DIR/llvm-ar"
	[ -x "$CC_BIN" ] || { echo "[ERROR] compiler not found: $CC_BIN"; exit 1; }
	echo " ndk:      $NDK (API $API_LEVEL)"
fi

# Ensure the Rust target is installed when rustup is available. `pkg install
# rust` may already ship it, so a rustup failure is a warning, not a stop.
if command -v rustup >/dev/null 2>&1; then
	if ! rustup target list --installed 2>/dev/null | grep -qx "$TARGET_TRIPLE"; then
		echo "           installing rust target $TARGET_TRIPLE ..."
		rustup target add "$TARGET_TRIPLE" || echo " warning:  rustup target add failed; continuing."
	fi
fi

# ─── memory plan ──────────────────────────────────────────────────────────

AVAIL_MB="$(mem_available_mb)"
CPUS="$(cpu_count)"

if [ -n "$JOBS" ]; then
	PLANNED_JOBS="$JOBS"
	JOBS_SOURCE="--jobs"
elif [ "$LOW_MEM" -eq 1 ]; then
	PLANNED_JOBS=1
	JOBS_SOURCE="--low-mem"
else
	PLANNED_JOBS="$(compute_jobs "$AVAIL_MB" "$CPUS" "$PER_JOB_MB" "$RESERVE_MB")"
	JOBS_SOURCE="auto"
fi
if [ "$PLANNED_JOBS" -le 1 ] && [ -z "$JOBS" ]; then
	LOW_MEM=1
fi

if [ "$AVAIL_MB" -gt 0 ]; then
	echo " memory:   ${AVAIL_MB} MiB available, ${CPUS} cpus"
	echo " jobs:     ${PLANNED_JOBS} (${JOBS_SOURCE}, ~${PER_JOB_MB} MiB/job, ${RESERVE_MB} MiB reserve)"
else
	echo " memory:   unknown, ${CPUS} cpus -> jobs ${PLANNED_JOBS}"
fi
if [ "$AVAIL_MB" -gt 0 ] && [ "$AVAIL_MB" -lt $((PER_JOB_MB + RESERVE_MB)) ]; then
	echo " warning:  free memory is below one job's budget; expect a slow build."
	echo "           close other apps, or add zram/swap if the build is killed."
fi
echo

export CARGO_BUILD_JOBS="$PLANNED_JOBS"
export MAKEFLAGS="-j${PLANNED_JOBS}"

# The C deps compile through `cc`, which looks for the per-target names in
# this order: CC_<triple>, CC_<triple with - and . as _>, then HOST_CC/CC.
# Only the underscored spelling is reachable from a shell - a hyphen is not a
# valid identifier, so `export "CC_aarch64-linux-android=clang"` fails with
# "not a valid identifier" and `set -e` stops the script - and cc-rs tries the
# underscored form second, so setting it is enough. The unprefixed CC/AR cover
# the crates that read those directly.
export "CC_${TARGET_ENV_SUFFIX}=$CC_BIN"
export "AR_${TARGET_ENV_SUFFIX}=$AR_BIN"
export CC="$CC_BIN"
export AR="$AR_BIN"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_BIN"

# Cross builds need the target to be explicit; a native Termux build does too,
# because the host triple (aarch64-linux-android or a GNU one) may differ from
# the artifact we want.
export CARGO_BUILD_TARGET="$TARGET_TRIPLE"

if [ "$LOW_MEM" -eq 1 ]; then
	export CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-off}"
	export CARGO_PROFILE_RELEASE_DEBUG="${CARGO_PROFILE_RELEASE_DEBUG:-0}"
	echo " low-mem:  LTO=${CARGO_PROFILE_RELEASE_LTO} (codegen-units stays 1: the low-memory setting)"
	echo
fi

# ─── frontend ─────────────────────────────────────────────────────────────

if [ "$BUILD_FRONTEND" -eq 1 ]; then
	echo "[1/3] Building frontend ..."
	[ -f "$WEB/package.json" ] || { echo "[ERROR] web/package.json not found - run from the repo root."; exit 1; }
	cd "$WEB"
	if ! npm ls --depth=0 >/dev/null 2>&1; then
		echo "      Frontend dependencies need installation. Running npm ci ..."
		npm ci
	fi
	# Vite is memory-hungry; cap Node's heap to half of free, clamped.
	if [ "$AVAIL_MB" -gt 0 ]; then
		NODE_HEAP_MB=$((AVAIL_MB / 2))
		[ "$NODE_HEAP_MB" -gt 2048 ] && NODE_HEAP_MB=2048
		[ "$NODE_HEAP_MB" -lt 512 ] && NODE_HEAP_MB=512
		export NODE_OPTIONS="${NODE_OPTIONS:-} --max-old-space-size=${NODE_HEAP_MB}"
	fi
	npm run build
	[ -f "$WEB/dist/index.html" ] || { echo "[ERROR] web/dist/index.html missing after the build."; exit 1; }
	echo "      frontend OK - web/dist is ready"
	cd "$ROOT"
else
	echo "[1/3] Skipping frontend (--no-frontend); using existing web/dist"
	[ -f "$WEB/dist/index.html" ] || { echo "[ERROR] web/dist/index.html missing; drop --no-frontend."; exit 1; }
fi

# ─── backend ──────────────────────────────────────────────────────────────

echo
echo "[2/3] Building backend (embeds web/dist) ..."
cd "$ROOT"
cargo build --release --locked -p ninerustrouter --target "$TARGET_TRIPLE" -j "$PLANNED_JOBS"

BIN="$ROOT/target/$TARGET_TRIPLE/release/ninerustrouter"
[ -f "$BIN" ] || { echo "[ERROR] release binary not found: $BIN"; exit 1; }

# ─── copy ─────────────────────────────────────────────────────────────────

echo
echo "[3/3] Copying the binary to ninerustrouter-binary/ ..."
mkdir -p "$OUT"
ASSET="ninerustrouter-linux-android-aarch64"
cp -f "$BIN" "$OUT/$ASSET"
chmod +x "$OUT/$ASSET"

if [ "$RELEASE_NAME" -eq 1 ]; then
	VERSION="$(tr -d '[:space:]' <"$ROOT/PROJECT_VERSION")"
	# Same archive the CI job publishes, member for member: a tarball holding
	# the bare executable, so unpacking yields `ninerustrouter` with no version
	# in the name. Staged through a temp dir because the output directory keeps
	# the versioned copy under its own name.
	STAGE="$(mktemp -d)"
	trap 'rm -rf "$STAGE"' EXIT
	cp -f "$BIN" "$STAGE/ninerustrouter"
	chmod +x "$STAGE/ninerustrouter"
	rm -f "$OUT/${ASSET}-${VERSION}.tar.gz"
	tar -czf "$OUT/${ASSET}-${VERSION}.tar.gz" -C "$STAGE" ninerustrouter
	cp -f "$BIN" "$OUT/${ASSET}-${VERSION}"
	echo "      asset: $OUT/${ASSET}-${VERSION}.tar.gz"
fi

echo
echo "============================================================"
echo " Build complete"
echo "   binary: $OUT/$ASSET"
echo "   size:   $(wc -c <"$OUT/$ASSET" | tr -d ' ') bytes"
echo "   target: $TARGET_TRIPLE"
echo "============================================================"

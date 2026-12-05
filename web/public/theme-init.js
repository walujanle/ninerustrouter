(() => {
	let theme = "system";
	try {
		theme = JSON.parse(localStorage.getItem("theme"))?.state?.theme ?? theme;
	} catch {
		// Use the browser preference when saved settings are unavailable.
	}
	if (
		theme === "dark" ||
		(theme === "system" && matchMedia("(prefers-color-scheme: dark)").matches)
	) {
		document.documentElement.classList.add("dark");
	}
})();

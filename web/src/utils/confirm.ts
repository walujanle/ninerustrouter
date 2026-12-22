import { shallowRef } from "vue";

export interface Question {
	title: string;
	message: string;
	confirmText?: string;
	variant?: "primary" | "danger";
}

/** The open question. `ConfirmModal`, mounted once in `App.vue`, shows it. */
export const pendingQuestion = shallowRef<
	(Question & { answer: (confirmed: boolean) => void }) | null
>(null);

/** Ask before a change. Resolves to false when the dialog is dismissed. */
export function confirmAction(question: Question): Promise<boolean> {
	pendingQuestion.value?.answer(false);
	return new Promise((resolve) => {
		pendingQuestion.value = {
			...question,
			answer(confirmed) {
				pendingQuestion.value = null;
				resolve(confirmed);
			},
		};
	});
}

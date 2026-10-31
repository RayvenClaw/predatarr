import { fireEvent, screen, within } from "@testing-library/react";

/** Answers the question a dialog asks before it drops unsaved input. */
export function answerDiscard(answer: "Keep editing" | "Discard" | "Close") {
  const question = screen.getByRole("alertdialog");
  fireEvent.click(within(question).getByRole("button", { name: answer }));
  return question.textContent ?? "";
}

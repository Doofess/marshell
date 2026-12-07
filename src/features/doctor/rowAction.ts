import type { DoctorAction } from "../../generated/DoctorAction";

/** Each action's visible text, at rest and while its request runs. A new `DoctorAction` must be given its words here. */
const LABELS: Record<DoctorAction, { idle: string; busy: string }> = {
  useCopy: { idle: "Use this copy's text", busy: "Preparing…" },
};

/** The button's visible text: short, and busy while its request runs. */
export const actionLabel = (action: DoctorAction, busy: boolean) => (busy ? LABELS[action].busy : LABELS[action].idle);

/** The button's accessible name: its visible text first, then the row it belongs to. */
export const actionName = (action: DoctorAction, title: string, busy: boolean) => `${actionLabel(action, busy)}: ${title}`;

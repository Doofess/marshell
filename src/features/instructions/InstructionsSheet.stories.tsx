import type { Meta, StoryObj } from "@storybook/react-vite";
import { ThemePair } from "../../design/ThemePair";
import { CopiesReview } from "./CopiesReview";
import { COPIES_PREVIEW } from "./fixtures";

const meta: Meta = { title: "Instructions sheet", parameters: { layout: "fullscreen" } };
export default meta;

const noop = () => {};
const sheet = (conflict = false) => <CopiesReview title={COPIES_PREVIEW.title} preview={COPIES_PREVIEW} busy={false} conflict={conflict} onApply={noop} onCancel={noop} onReload={noop} />;

export const CopiesToUpdate: StoryObj = { render: () => <ThemePair label="The exact change to each copy, with Cancel and Apply; focus starts on the title" stack>{sheet()}</ThemePair> };
export const ChangedSince: StoryObj = { render: () => <ThemePair label="A file changed after the preview: Reload and Cancel only" stack>{sheet(true)}</ThemePair> };

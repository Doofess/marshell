/**
 * The common words StackADE's row phrases write in Title Case (`toRow.ts` and the adapters' `status.rs` lines). A word that is
 * not here is a name (Bash, PowerShell, Claude, API, a configured server or a program) or text the harness wrote, and keeps its
 * capitals.
 */
const COMMON = new Set([
  "Account", "Allowed", "Arrives", "Attention", "Billing", "Code", "Command", "Edit", "Editing", "Ended", "Error", "Exit", "Exited",
  "Failed", "Fetch", "Fetching", "File", "Files", "Found", "Has", "Hit", "Hooks", "Idle", "Invalid", "Is", "Last", "Limit", "Limited",
  "Min", "Model", "Not", "Organization", "Output", "Overloaded", "Page", "Problem", "Progress", "Question", "Rate", "Reached", "Read",
  "Reading", "Reply", "Request", "Run", "Running", "Same", "Search", "Searching", "Server", "Set", "Sign-In", "Status", "Subagent",
  "Subagents", "Thinking", "Time", "Tool", "Up", "Use", "Using", "Wants", "Waiting", "Web", "Working", "You", "Your",
]);

/**
 * The words of a wait (#801), matched whole: "Plan", "Folder" or "Terminal" alone could be part of an MCP server's name
 * or of a program's own message.
 */
const WAITS = new Map(
  [
    "Has a plan to approve",
    "Has a plan to start",
    "Asks to trust this folder",
    "Hooks need review",
    "Needs permission",
    "Needs sign-in",
    "Waiting for you in the terminal",
    "Command finished",
  ].map((said) => [said.toLowerCase(), said]),
);

/** The parts after a " · " that are StackADE's own and not a harness's text (a recap, a note): only these are recased. */
const OWN_TAILS = new Set(["Status Limited", "Set Up"]);

const lowerFirst = (word: string): string => word.replace(/^(\W*)([A-Z])/, (_, lead: string, c: string) => lead + c.toLowerCase());

/** Words after the first, each lowercased when it is one of StackADE's common words. */
function lowerCommon(text: string): string {
  return text
    .split(" ")
    .map((word, i) => (i > 0 && COMMON.has(word.replace(/^\W+|\W+$/g, "")) ? lowerFirst(word) : word))
    .join(" ");
}

/**
 * A row phrase as it reads inside a sentence ("Wants to run Bash"): the owner's ruling on #460. StackADE's own words take sentence
 * case and a name keeps its capitals. An MCP server's configured name ("Using My Server") and the harness's text after a " · "
 * (a recap) are never recased.
 */
export function inSentence(phrase: string): string {
  const [head = "", ...tail] = phrase.split(" · ");
  const first = WAITS.get(head.toLowerCase()) ?? (head === "Using a Tool" ? "Using a tool" : head.startsWith("Using ") ? head : lowerCommon(head));
  return [first, ...tail.map((part) => (OWN_TAILS.has(part) ? lowerFirst(part).replace(/ ([A-Z])/g, (m) => m.toLowerCase()) : part))].join(" · ");
}

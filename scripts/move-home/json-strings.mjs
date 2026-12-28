// Finds the strings of a JSON text where they stand, so one can be written anew and every other byte stays as it was:
// a parse and a write would change number forms, escapes and the order of number-like keys.

/**
 * Every string in `text`, in order: `at` is its place (`["tabs", 0, "cwd"]`; a key has its own place, and `isKey`),
 * `value` what it says, `start` and `end` where it stands, quotes included. Throws for a text that isn't JSON.
 */
export function jsonStrings(text) {
  JSON.parse(text); // From here on the text is known to be whole.
  const found = [];
  let i = 0;
  const space = () => {
    while (/\s/.test(text[i] ?? "")) i++;
  };
  const string = () => {
    const start = i++;
    while (text[i] !== '"') i += text[i] === "\\" ? 2 : 1;
    i++;
    return { value: JSON.parse(text.slice(start, i)), start, end: i };
  };
  /** The members between the brackets, `one` reading each. */
  const members = (close, one) => {
    i++;
    space();
    for (let n = 0; text[i] !== close; n++) {
      one(n);
      space();
      if (text[i] === ",") i++;
      space();
    }
    i++;
  };
  const value = (at) => {
    space();
    if (text[i] === '"') found.push({ at, isKey: false, ...string() });
    else if (text[i] === "[") members("]", (n) => value([...at, n]));
    else if (text[i] === "{") {
      members("}", () => {
        const key = string();
        found.push({ at: [...at, key.value], isKey: true, ...key });
        space();
        i++; // the colon
        value([...at, key.value]);
      });
    } else while (i < text.length && !/[\s,\]}]/.test(text[i])) i++;
  };
  value([]);
  return found;
}

/** `text` with each string that `change` gives another value for written anew. `change` gets what `jsonStrings` found. */
export function rewriteStrings(text, change) {
  let out = "";
  let done = 0;
  for (const found of jsonStrings(text)) {
    const value = change(found);
    if (value === found.value) continue;
    out += text.slice(done, found.start) + JSON.stringify(value);
    done = found.end;
  }
  return out + text.slice(done);
}

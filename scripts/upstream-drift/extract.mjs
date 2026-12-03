// Reads the wire manifest out of AWS's source: the constants, the types and the fields
// that `upstreams.mjs` names, one to a line, each with the file it is of.

const TOKEN =
  /(?<space>[ \t\r]+)|(?<newline>\n)|(?<comment>\/\/[^\n]*|\/\*[\s\S]*?\*\/)|(?<word>[\p{L}_][\p{L}\p{Nd}_]*)|(?<literal>`[^`]*`|"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)+'|\.?\d(?:[eEpP][+-]|[\w.])*)|(?<mark>[^\s`"'])/uy;

const OPEN = new Set(["(", "[", "{"]);
const CLOSE = new Set([")", "]", "}"]);

/** The tokens of Go source, with a semicolon wherever a line ends a statement. */
function tokens(text) {
  const found = [];
  let spaced = false;
  const endLine = () => {
    const last = found.at(-1);
    if (last && (last.kind !== "mark" || CLOSE.has(last.text))) {
      found.push({ kind: "mark", text: ";", spaced: false });
    }
    spaced = true;
  };
  TOKEN.lastIndex = 0;
  while (TOKEN.lastIndex < text.length) {
    const at = TOKEN.lastIndex;
    const match = TOKEN.exec(text);
    if (!match) throw new Error(`no Go at character ${at}`);
    const [kind, value] = Object.entries(match.groups).find(([, it]) => it);
    if (kind === "newline") endLine();
    else if (kind === "space") spaced = true;
    else if (kind === "comment") {
      if (value.includes("\n")) endLine();
      spaced = true;
    } else {
      found.push({ kind, text: value, spaced });
      spaced = false;
    }
  }
  endLine();
  return found;
}

/** Splits tokens at a mark that is inside no brackets. */
function split(list, mark) {
  const parts = [[]];
  let depth = 0;
  for (const token of list) {
    if (token.kind === "mark") {
      if (OPEN.has(token.text)) depth += 1;
      if (CLOSE.has(token.text)) depth -= 1;
      if (depth < 0) throw new Error("a bracket that nothing opens");
      if (depth === 0 && token.text === mark) {
        parts.push([]);
        continue;
      }
    }
    parts.at(-1).push(token);
  }
  if (depth !== 0) throw new Error("a bracket that nothing closes");
  return parts.filter((part) => part.length > 0);
}

const source = (list) =>
  list
    .map(({ text, spaced }, at) => (at > 0 && spaced ? ` ${text}` : text))
    .join("");

const is = (token, text) => token?.kind === "mark" && token.text === text;

/** The specs of a `const` or `type` declaration, with or without brackets around them. */
const specs = ([, ...rest]) =>
  is(rest[0], "(") ? split(rest.slice(1, -1), ";") : [rest];

/** What a `const` declaration declares. */
function constants(declaration) {
  let repeated;
  return specs(declaration).map((spec, iota) => {
    const equals = spec.findIndex((token) => is(token, "="));
    const left = equals < 0 ? spec : spec.slice(0, equals);
    const words = left.filter((token) => token.kind === "word");
    const names = [words[0]];
    while (is(left[names.length * 2 - 1], ",")) {
      names.push(left[names.length * 2]);
    }
    const type = source(left.slice(names.length * 2 - 1));
    if (equals >= 0) repeated = { type, value: spec.slice(equals + 1) };
    if (!repeated) throw new Error("a constant with no value");
    const { value } = repeated;
    const counted = value.some((token) => token.text === "iota");
    return {
      names: names.map(({ text }) => text),
      type: equals < 0 ? repeated.type : type,
      lines: [
        `const ${source(left)}${equals < 0 && repeated.type ? ` ${repeated.type}` : ""} = ${source(value)}${counted ? ` (iota is ${iota})` : ""}`,
      ],
    };
  });
}

/** The fields of a struct that may cross the wire: the exported ones. */
function fields(name, body) {
  return split(body, ";").flatMap((field) => {
    const exported = (text) => /^\p{Lu}/u.test(text);
    if (field.length > 1 && field[0].kind === "word" && !is(field[1], ".")) {
      const names = [field[0]];
      while (is(field[names.length * 2 - 1], ",")) {
        names.push(field[names.length * 2]);
      }
      const type = source(field.slice(names.length * 2 - 1));
      return names
        .filter(({ text }) => exported(text))
        .map(({ text }) => `${name}.${text} ${type}`);
    }
    const embedded = field.findLast((token) => token.kind === "word");
    return exported(embedded.text) ? [`${name} embeds ${source(field)}`] : [];
  });
}

/** What a `type` declaration declares, without the interfaces. */
function types(declaration) {
  return specs(declaration).flatMap(([{ text: name }, ...type]) => {
    if (["interface", "func"].includes(type[0].text)) return [];
    const lines =
      type[0].text === "struct"
        ? [`type ${name} struct`, ...fields(name, type.slice(2, -1))]
        : [`type ${name} ${source(type)}`];
    return [{ names: [name], lines }];
  });
}

/** The constants and the types that a Go file declares. */
function declarations(text) {
  return split(tokens(text), ";").flatMap((declaration) => {
    if (declaration[0].text === "const") return constants(declaration);
    if (declaration[0].text === "type") return types(declaration);
    return [];
  });
}

/** Text with all but plain characters escaped, so that a line is one line and looks like what it is. */
const plain = (text) =>
  text.replace(
    /[^ -~]/gu,
    (character) => `\\u{${character.codePointAt(0).toString(16)}}`,
  );

/** What the manifest holds of one file. */
function lines({ path, all, names, types = [] }, text) {
  if (text === undefined) throw new Error(`${path} is not there`);
  let declared;
  try {
    declared = declarations(text);
  } catch (error) {
    throw new Error(`${path} cannot be read: ${error.message}`);
  }
  const missing = [
    ...names.filter((name) => !declared.some((it) => it.names.includes(name))),
    ...types.filter((type) => !declared.some((it) => it.type === type)),
  ];
  if (missing.length > 0) {
    throw new Error(`${path} declares no ${missing.join(", no ")}`);
  }
  return declared
    .filter(
      (it) =>
        all ||
        types.includes(it.type) ||
        it.names.some((name) => names.includes(name)),
    )
    .flatMap((it) => it.lines.map((line) => `${path} ${line}`));
}

/**
 * The wire manifest of `files`. `read` gives a file's text at the version wanted, or
 * nothing if there is no such file.
 */
export function extract(files, read) {
  return files
    .flatMap((file) => lines(file, read(file.path)))
    .map((line) => `${plain(line)}\n`)
    .join("");
}

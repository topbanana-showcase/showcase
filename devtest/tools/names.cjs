// Reads scripts with node's own reader of JavaScript (acorn, that comes with node:
// hence --expose-internals) and says which names each one uses that it doesn't have
// itself, which `Name.thing`, and what is asked of the app. In:
// [{ file, text }], out: [{ file, free, things, calls }].
const acorn = require("internal/deps/acorn/acorn/dist/acorn");
const { text: all } = require("node:stream/consumers");

function read({ file, text }) {
  const tree = acorn.parse(text, { ecmaVersion: "latest", sourceType: "script", locations: true }), uses = [], things = [], given = [], calls = [];
  const scope = (up, fn) => ({ up, fn, names: new Set() }), top = scope(null, true), home = (s) => (s.fn ? s : home(s.up));
  const has = (s, n) => (s ? s.names.has(n) || has(s.up, n) : false);
  // The names a declaration makes, and what stands in it is used: `{ a = b }`.
  function names(p, s, put) {
    if (!p) return;
    if (p.type === "Identifier") put(p.name);
    else if (p.type === "ObjectPattern") for (const x of p.properties) { if (x.computed) walk(x.key, s); names(x.type === "RestElement" ? x.argument : x.value, s, put); }
    else if (p.type === "ArrayPattern") p.elements.forEach((x) => names(x, s, put));
    else if (p.type === "AssignmentPattern") { names(p.left, s, put); walk(p.right, s); }
    else if (p.type === "RestElement") names(p.argument, s, put);
  }
  function func(n, s) {
    const at = scope(s, true); at.names.add("arguments");
    if (n.type === "FunctionExpression" && n.id) at.names.add(n.id.name);
    n.params.forEach((p) => names(p, at, (x) => at.names.add(x)));
    if (n.body.type === "BlockStatement") n.body.body.forEach((x) => walk(x, at)); else walk(n.body, at);
  }
  const say = (o, thing, s, node) => o.type === "Identifier" && things.push({ name: o.name, thing, s, line: node.loc.start.line });
  function walk(n, s) {
    if (!n || typeof n !== "object") return;
    if (Array.isArray(n)) return n.forEach((x) => walk(x, s));
    switch (n.type) {
      case "Identifier": uses.push({ name: n.name, s, line: n.loc.start.line }); return;
      case "CallExpression": { const [a, b] = n.arguments; if (n.callee.type === "Identifier" && a?.type === "Literal" && /^[a-z]+(_[a-z]+)*$/.test(a.value)) calls.push({ by: n.callee.name, cmd: a.value, args: !b ? [] : b.type === "ObjectExpression" && !b.properties.some((p) => p.type === "SpreadElement") ? b.properties.map((p) => p.key.name) : null, line: n.loc.start.line }); break; }
      case "UnaryExpression": if (n.operator === "typeof" && n.argument.type === "Identifier") return; break;
      case "MemberExpression": walk(n.object, s); if (n.computed) walk(n.property, s); else say(n.object, n.property.name, s, n.property); return;
      case "AssignmentExpression": if (n.left.type === "MemberExpression" && !n.left.computed && n.left.object.type === "Identifier") given.push({ name: n.left.object.name, thing: n.left.property.name, s }); break;
      case "Property": case "PropertyDefinition": case "MethodDefinition": if (n.computed) walk(n.key, s); walk(n.value, s); return;
      case "VariableDeclaration": for (const d of n.declarations) { const to = n.kind === "var" ? home(s) : s; names(d.id, s, (x) => to.names.add(x)); if (d.id.type === "ObjectPattern" && d.init) for (const p of d.id.properties) if (p.key && !p.computed && !(p.value.type === "AssignmentPattern")) say(d.init, p.key.name ?? p.key.value, s, p); walk(d.init, s); } return;
      case "FunctionDeclaration": s.names.add(n.id.name); return func(n, s);
      case "FunctionExpression": case "ArrowFunctionExpression": return func(n, s);
      case "ClassDeclaration": case "ClassExpression": { let at = s; if (n.type === "ClassDeclaration") s.names.add(n.id.name); else if (n.id) (at = scope(s)).names.add(n.id.name); walk(n.superClass, at); return walk(n.body, at); }
      case "BlockStatement": case "ForStatement": case "ForInStatement": case "ForOfStatement": case "SwitchStatement": s = scope(s); break;
      case "CatchClause": s = scope(s); names(n.param, s, (x) => s.names.add(x)); return walk(n.body, s);
      case "LabeledStatement": return walk(n.body, s);
      case "BreakStatement": case "ContinueStatement": return;
    }
    for (const k in n) if (k !== "loc" && n[k] && typeof n[k] === "object") walk(n[k], s);
  }
  walk(tree.body, top);
  const mine = (x) => { for (let s = x.s; s && s !== top; s = s.up) if (s.names.has(x.name)) return false; return true; }; // not a local of the same name
  const flat = (l) => l.filter(mine).map(({ s, ...x }) => x);
  return { file, top: [...top.names], free: uses.filter((x) => !has(x.s, x.name)).map(({ s, ...x }) => x), things: flat(things), given: flat(given), calls };
}
all(process.stdin).then((t) => process.stdout.write(JSON.stringify(JSON.parse(t).map(read))));

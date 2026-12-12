// Figma の file「Aero TUI — Core」の全変数を、正規形(1 変数 1 行、タブ区切り)にして、行数・長さ・ハッシュを返す。
// Figma の MCP の `use_figma` に、このファイルの中身をそのまま渡して実行する(読み取りだけ。手順は README.md)。
//
// 行の形: collection \t name \t type \t 値(モードの順) … \t description
// 先頭に、コレクションごとのモード名の行(`@modes \t collection \t モード名 …`)を足し、全体を文字の順に並べる。
// 同じ形を `aero-themes canon` が手元のトークンから作るので、ハッシュが同じなら、Figma と手元の値は同じである。
//
// KNOWN に `aero-themes canon --known` の出力(行ごとのハッシュ)を貼ると、手元と違う行(changed)と、
// Figma にない名前(missingInFigma)だけを返す。null のままなら、行数・長さ・ハッシュだけを返す。
const KNOWN = null;

const fnv = (s) => { let h = 2166136261; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619) >>> 0; } return h; };
const cols = await figma.variables.getLocalVariableCollectionsAsync();
const vars = await figma.variables.getLocalVariablesAsync();
const byId = new Map(vars.map((v) => [v.id, v]));
const colName = new Map(cols.map((c) => [c.id, c.name]));
const num = (x) => Math.round(x * 10000) / 10000;
const h2 = (x) => Math.round(x * 255).toString(16).padStart(2, '0').toUpperCase();
const TYPE = { COLOR: 'color', FLOAT: 'number', STRING: 'string' };
const clean = (s, where) => { if (/[\t\n\r]/.test(s)) throw new Error('タブか改行を含む: ' + where); return s; };
const lines = [];
for (const c of cols) {
  lines.push(['@modes', c.name, ...c.modes.map((m) => clean(m.name, c.name))].join('\t'));
  for (const id of c.variableIds) {
    const v = byId.get(id);
    if (!v) throw new Error('変数がない: ' + id);
    if (!TYPE[v.resolvedType]) throw new Error('扱えない型: ' + v.name + ' ' + v.resolvedType);
    const vals = c.modes.map((m) => {
      const raw = v.valuesByMode[m.modeId];
      if (raw && typeof raw === 'object' && raw.type === 'VARIABLE_ALIAS') {
        const t = byId.get(raw.id);
        if (!t) throw new Error('別名の先がない: ' + v.name);
        return '{' + colName.get(t.variableCollectionId) + ':' + t.name + '}';
      }
      if (v.resolvedType === 'COLOR') return '#' + h2(raw.r) + h2(raw.g) + h2(raw.b) + (raw.a < 1 ? h2(raw.a) : '');
      if (v.resolvedType === 'FLOAT') return String(num(raw));
      return clean(String(raw), v.name);
    });
    lines.push([c.name, v.name, TYPE[v.resolvedType], ...vals, clean(v.description || '', v.name)].join('\t'));
  }
}
lines.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
const text = lines.join('\n');
const res = { lines: lines.length, length: text.length, fnv1a: fnv(text) };
if (KNOWN) {
  const known = new Map(KNOWN);
  const seen = new Set();
  res.changed = [];
  for (const l of lines) {
    const p = l.split('\t');
    const k = p[0] + '|' + p[1];
    seen.add(k);
    if (known.get(k) !== fnv(l)) res.changed.push(l);
  }
  res.missingInFigma = [...known.keys()].filter((k) => !seen.has(k));
}
return res;

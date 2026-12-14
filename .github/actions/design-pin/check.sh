#!/usr/bin/env bash
# 各画面が持つ、デザイン正本の複写の固定(design-pin.toml)を検査する(ADR-1685。正本の置き場は ADR-1925)。
# 先行例: 裁定ページの保存先 Schema を、commit で固定した URL と sha256 で固定する bash 検査(個人の記録のリポジトリの型)。
#
# 正本は、デザインシステムのリポジトリ(非公開)にある。pin は、その中の相対パス(`name`)と commit と sha256 で複写を固定する。
# URL も、正本のリポジトリの名前も、pin には書かない(所有者名が各画面のファイルに入らない。main などの浮動した参照も書けない)。
#
#   [[file]]
#   commit = "<40 桁の小文字 16 進>"
#   name   = "web/aero.tailwind.config.cjs"      # 正本のリポジトリの中の相対パス(web/…・tokens/…・ledger/…)
#   sha256 = "<64 桁の小文字 16 進>"
#   path   = "vendor/aero.tailwind.config.cjs"   # 呼び出し側のリポジトリにある複写
#
# 1 枚だけの HTML(Artifact の雛形)は、正本を別のファイルとして置けない。その複写は、HTML の中の印を付けた区間に置き、
# `begin`・`end` で区間を指す(両方か、どちらも書かない)。区間は、`begin` を含む行の次の行から、`end` を含む行の前の行まで。
# 区間の内容(行ごとに改行を付けたもの)の sha256 が、pin の sha256(= 正本のファイルの sha256)と一致しなければならない。
#
#   [[file]]
#   commit = "<40 桁の小文字 16 進>"
#   name   = "web/behavior.js"
#   sha256 = "<64 桁の小文字 16 進>"
#   path   = "src/page.html"
#   begin  = "design-pin:begin behavior.js"   # この語を含む行が 1 行だけ
#   end    = "design-pin:end behavior.js"     # この語を含む行が 1 行だけ(begin より後)
#
# 検査は 2 つ。
#   1. commit が 40 桁の 16 進で、name が正本の中の相対パスであること。
#   2. path の複写(`begin`・`end` があれば、その区間)の sha256 が、pin の sha256 と一致すること。
# 正本の内容との照合は、ここでは行わない。正本のリポジトリは非公開で、ほかのリポジトリの CI から読めない。照合は、`sync` が
# 手元の正本の checkout に対して行う(pin の commit と sha256 は、`sync` だけが書く)。
#
# 旧形式(通さない): `name` が 1 つのファイル名だけ(`aero.tailwind.config.cjs`)の pin は、正本が公開の dotfiles の
# `config/web/` にあったときの形である。移行のあいだは通していたが、どの面からも無くなったので、2026-12-14 から検査 1 で落とす
# (ADR-1925 D2 の移行期間の終わり)。直し方は、name を正本の中の相対パス(web/<名前> など)に直してから sync する。
#
# 使い方:
#   PIN_FILE=design-pin.toml bash .github/actions/design-pin/check.sh
#   bash .github/actions/design-pin/check.sh sync --source-dir <正本の checkout のルート> [--pin design-pin.toml] [--commit <40 桁>] [<name>...]
#   bash .github/actions/design-pin/check.sh --selftest
#
# `sync` は、正本(--source-dir。デザインシステムのリポジトリの checkout のルート)の内容を、pin の複写(`path`。
# `begin`・`end` があれば、その区間)に書き込み、pin の `commit` と `sha256` を、書いた内容に合わせて書き換える。複写・commit・sha256 を
# 手で合わせる作業(複写して、sha256sum を取り、pin を書き換え、複写し直して照合する)を、1 本にしたもの。表現できない状態を作らない:
# 複写と pin が食い違う状態は、`sync` の後に必ず `check` が通る形でしか作れない。
#   - 正本の内容がすでに pin の sha256 と一致する項目は、何も書かない(commit も動かさない。冪等)。
#   - commit は、既定で、正本のファイルを最後に変えた commit(`git -C <source-dir> log -n1 -- <name>`)。正本が未コミットなら失敗する
#     (pin の commit に、書く内容が入っていないといけない)。--commit で明示すれば、その commit を使う(手元の checkout にある commit に限る)。
#   - <name> を渡すと、その name の項目だけを同期する(渡さなければ、pin の全項目)。
#
# 道具: bash + yq + jq + sha256sum(GitHub の ubuntu runner に入っている)。sync は git も使う。
set -euo pipefail

# region <path> <begin> <end>: begin を含む行の次の行から、end を含む行の前の行までを、行ごとに改行を付けて出す。
region() {
  awk -v b="$2" -v e="$3" '
    state == 0 && index($0, b) { state = 1; next }
    state == 1 && index($0, e) { state = 2; next }
    state == 1 { print }
  ' "$1"
}

# name_form <name>: `new`(正本の中の相対パス。web/…・tokens/…・ledger/…)、`old`(1 つのファイル名だけ。もう通さない旧形式)、`bad`。
name_form() {
  local name="$1" seg rest
  if [[ "$name" =~ ^(web|tokens|ledger)(/[A-Za-z0-9._-]+)+$ ]]; then
    rest="$name"
    while [[ -n "$rest" ]]; do
      seg="${rest%%/*}"
      [[ "$seg" == .* ]] && { echo bad; return; }
      [[ "$rest" == */* ]] && rest="${rest#*/}" || rest=""
    done
    echo new
  elif [[ "$name" =~ ^[A-Za-z0-9._-]+$ && "$name" != .* ]]; then
    echo old
  else
    echo bad
  fi
}

check() {
  local pin_file="$1"
  for cmd in yq jq sha256sum; do
    if ! command -v "$cmd" > /dev/null 2>&1; then
      echo "::error::$cmd が見つかりません"
      return 2
    fi
  done
  if [[ ! -f "$pin_file" ]]; then
    echo "::error::pin のファイル $pin_file がない"
    return 1
  fi
  local pin count
  pin="$(yq -p toml -o json "$pin_file")"
  count="$(jq -r '(.file // []) | length' <<< "$pin")"
  if [[ "$count" -lt 1 ]]; then
    echo "::error::$pin_file に [[file]] が 1 つもない"
    return 1
  fi
  local fail=0 i commit name want path got begin end nb ne
  for ((i = 0; i < count; i++)); do
    commit="$(jq -r ".file[$i].commit // empty" <<< "$pin")"
    name="$(jq -r ".file[$i].name // empty" <<< "$pin")"
    want="$(jq -r ".file[$i].sha256 // empty" <<< "$pin")"
    path="$(jq -r ".file[$i].path // empty" <<< "$pin")"
    if [[ -z "$commit" || -z "$name" || -z "$want" || -z "$path" ]]; then
      echo "::error::$pin_file の [[file]] #$((i + 1)) に commit・name・sha256・path が揃っていない"
      fail=1
      continue
    fi
    if [[ ! "$commit" =~ ^[0-9a-f]{40}$ ]]; then
      echo "::error::$pin_file の commit が 40 桁の小文字 16 進でない(main などの浮動した参照は書けない): $commit"
      fail=1
      continue
    fi
    case "$(name_form "$name")" in
      new) ;;
      old)
        echo "::error::$pin_file の name($name)は旧形式(ファイル名だけ)。正本の中の相対パス(web/$name など)に直し、check.sh sync で複写・commit・sha256 を上げる"
        fail=1
        continue ;;
      *)
        echo "::error::$pin_file の name が、正本の中の相対パス(web/…・tokens/…・ledger/…)でない: $name"
        fail=1
        continue ;;
    esac
    if [[ ! "$want" =~ ^[0-9a-f]{64}$ ]]; then
      echo "::error::$pin_file の sha256 が 64 桁の小文字 16 進でない: $want"
      fail=1
      continue
    fi
    if [[ ! -f "$path" ]]; then
      echo "::error::複写 $path がない($pin_file の path)"
      fail=1
      continue
    fi
    begin="$(jq -r ".file[$i].begin // empty" <<< "$pin")"
    end="$(jq -r ".file[$i].end // empty" <<< "$pin")"
    if [[ -n "$begin" || -n "$end" ]]; then
      if [[ -z "$begin" || -z "$end" ]]; then
        echo "::error::$pin_file の [[file]] #$((i + 1)) の begin と end は、両方書くか、どちらも書かない"
        fail=1
        continue
      fi
      nb="$(grep -cF -- "$begin" "$path" || true)"
      ne="$(grep -cF -- "$end" "$path" || true)"
      if [[ "$nb" != 1 || "$ne" != 1 ]]; then
        echo "::error::複写 $path に、begin($begin)を含む行が $nb 行、end($end)を含む行が $ne 行ある(どちらも 1 行だけ)"
        fail=1
        continue
      fi
      if (($(grep -nF -- "$begin" "$path" | cut -d: -f1) >= $(grep -nF -- "$end" "$path" | cut -d: -f1))); then
        echo "::error::複写 $path の end($end)が begin($begin)より前にある"
        fail=1
        continue
      fi
      got="$(region "$path" "$begin" "$end" | sha256sum | cut -d' ' -f1)"
    else
      got="$(sha256sum "$path" | cut -d' ' -f1)"
    fi
    if [[ "$got" != "$want" ]]; then
      echo "::error::複写 $path の sha256 が pin と違う(pin=$want 実際=$got)。正本から複写し直し、pin を上げる"
      fail=1
    fi
  done
  return "$fail"
}

# set_pin_field <pin_file> <nth> <key> <value>: pin の nth(0 始まり)番目の [[file]] の `<key> = "…"` の行の値を書き換える。
# コメントと、行の桁揃え(`=` の前の空白)を保つ(TOML を再出力すると、コメントが消える)。
set_pin_field() {
  local pin_file="$1" nth="$2" key="$3" value="$4" tmp
  tmp="$(mktemp)"
  awk -v n="$nth" -v k="$key" -v v="$value" '
    /^\[\[file\]\]/ { idx++ }
    idx == n + 1 && $0 ~ "^" k "[ \t]*=" { sub(/=[ \t]*"[^"]*"/, "= \"" v "\""); done = 1 }
    { print }
    END { if (!done) exit 3 }
  ' "$pin_file" > "$tmp" || { rm -f "$tmp"; echo "::error::$pin_file の [[file]] #$((nth + 1)) に $key の行がない" >&2; return 1; }
  cat "$tmp" > "$pin_file"
  rm -f "$tmp"
}

# replace_region <path> <begin> <end> <source_file>: begin を含む行と end を含む行の間を、source_file の内容に置き換える(begin・end の行は残す)。
replace_region() {
  local path="$1" begin="$2" end="$3" src="$4" tmp
  tmp="$(mktemp)"
  awk -v b="$begin" -v e="$end" -v f="$src" '
    state == 0 { print; if (index($0, b)) { state = 1; while ((getline l < f) > 0) print l } next }
    state == 1 { if (index($0, e)) { state = 2; print } next }
    { print }
  ' "$path" > "$tmp"
  cat "$tmp" > "$path"
  rm -f "$tmp"
}

sync() {
  local pin_file="design-pin.toml" source_dir="" commit_arg="" names=()
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --pin) pin_file="${2:?--pin にファイルを渡す}"; shift 2 ;;
      --source-dir) source_dir="${2:?--source-dir にディレクトリを渡す}"; shift 2 ;;
      --commit) commit_arg="${2:?--commit に 40 桁の commit を渡す}"; shift 2 ;;
      -*) echo "::error::sync の引数が分からない: $1" >&2; return 2 ;;
      *) names+=("$1"); shift ;;
    esac
  done
  for cmd in yq jq sha256sum git; do
    command -v "$cmd" > /dev/null 2>&1 || { echo "::error::$cmd が見つかりません" >&2; return 2; }
  done
  [[ -f "$pin_file" ]] || { echo "::error::pin のファイル $pin_file がない" >&2; return 1; }
  [[ -n "$source_dir" ]] || { echo "::error::--source-dir に、正本(デザインシステムのリポジトリ)の checkout のルートを渡す" >&2; return 2; }
  [[ -d "$source_dir" ]] || { echo "::error::正本のディレクトリ $source_dir がない(--source-dir)" >&2; return 1; }
  if [[ -n "$commit_arg" && ! "$commit_arg" =~ ^[0-9a-f]{40}$ ]]; then
    echo "::error::--commit が 40 桁の小文字 16 進でない: $commit_arg" >&2
    return 2
  fi
  local pin count i name path begin end want src got commit changed=0 matched=0 tmp
  pin="$(yq -p toml -o json "$pin_file")"
  count="$(jq -r '(.file // []) | length' <<< "$pin")"
  [[ "$count" -ge 1 ]] || { echo "::error::$pin_file に [[file]] が 1 つもない" >&2; return 1; }
  tmp="$(mktemp)"
  for ((i = 0; i < count; i++)); do
    name="$(jq -r ".file[$i].name // empty" <<< "$pin")"
    path="$(jq -r ".file[$i].path // empty" <<< "$pin")"
    begin="$(jq -r ".file[$i].begin // empty" <<< "$pin")"
    end="$(jq -r ".file[$i].end // empty" <<< "$pin")"
    want="$(jq -r ".file[$i].sha256 // empty" <<< "$pin")"
    if [[ ${#names[@]} -gt 0 ]]; then
      local hit=0 n
      for n in "${names[@]}"; do [[ "$n" == "$name" ]] && hit=1; done
      [[ "$hit" == 1 ]] || continue
    fi
    matched=$((matched + 1))
    case "$(name_form "$name")" in
      new) ;;
      old)
        echo "::error::$pin_file の [[file]] #$((i + 1)) の name($name)は旧形式。正本の中の相対パス(web/$name など)に直してから sync する" >&2
        rm -f "$tmp"; return 1 ;;
      *)
        echo "::error::$pin_file の [[file]] #$((i + 1)) の name が、正本の中の相対パス(web/…・tokens/…・ledger/…)でない: $name" >&2
        rm -f "$tmp"; return 1 ;;
    esac
    if [[ -z "$path" ]]; then
      echo "::error::$pin_file の [[file]] #$((i + 1)) に path がない" >&2
      rm -f "$tmp"; return 1
    fi
    src="$source_dir/$name"
    [[ -f "$src" ]] || { echo "::error::正本 $src がない" >&2; rm -f "$tmp"; return 1; }
    got="$(sha256sum "$src" | cut -d' ' -f1)"
    if [[ "$got" == "$want" && -z "$commit_arg" ]]; then
      echo "ok   $name → $path: すでに pin と一致(書かない)"
      continue
    fi
    # pin の commit は、書く内容を含んでいなければならない。正本が未コミットなら、書かない。
    if [[ -n "$(git -C "$source_dir" status --porcelain -- "$name" 2> /dev/null)" ]]; then
      echo "::error::正本 $src に、commit していない変更がある。commit してから sync する(pin の commit が、書く内容を含むため)" >&2
      rm -f "$tmp"; return 1
    fi
    commit="$commit_arg"
    if [[ -z "$commit" ]]; then
      commit="$(git -C "$source_dir" log -n1 --format=%H -- "$name" 2> /dev/null || true)"
      [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || { echo "::error::$src を最後に変えた commit を、git から取れない(--commit で渡す)" >&2; rm -f "$tmp"; return 1; }
    elif git -C "$source_dir" cat-file -e "$commit^{commit}" 2> /dev/null; then
      if [[ "$(git -C "$source_dir" show "$commit:./$name" 2> /dev/null | sha256sum | cut -d' ' -f1)" != "$got" ]]; then
        echo "::error::--commit $commit の $name が、いまの正本と違う内容(別の commit か、正本に変更がある)" >&2
        rm -f "$tmp"; return 1
      fi
    else
      echo "::error::--commit $commit が、正本の checkout($source_dir)にない。fetch してから sync する(pin の commit が書く内容を含むことを、ここでしか確かめられない)" >&2
      rm -f "$tmp"; return 1
    fi
    if [[ -n "$begin" || -n "$end" ]]; then
      [[ -n "$begin" && -n "$end" && -f "$path" ]] || { echo "::error::$pin_file の [[file]] #$((i + 1)): begin と end は両方書き、複写 $path がある必要がある" >&2; rm -f "$tmp"; return 1; }
      if [[ "$(grep -cF -- "$begin" "$path" || true)" != 1 || "$(grep -cF -- "$end" "$path" || true)" != 1 ]]; then
        echo "::error::複写 $path に、begin($begin)・end($end)の印の行が、それぞれ 1 行ずつない(区間の印を先に置く)" >&2
        rm -f "$tmp"; return 1
      fi
      replace_region "$path" "$begin" "$end" "$src"
    else
      mkdir -p "$(dirname "$path")"
      cp "$src" "$path"
    fi
    set_pin_field "$pin_file" "$i" commit "$commit" || { rm -f "$tmp"; return 1; }
    set_pin_field "$pin_file" "$i" sha256 "$got" || { rm -f "$tmp"; return 1; }
    echo "sync $name → $path: commit=${commit:0:7} sha256=${got:0:12}"
    changed=$((changed + 1))
  done
  rm -f "$tmp"
  if [[ ${#names[@]} -gt 0 && "$matched" == 0 ]]; then
    echo "::error::$pin_file に、渡した name(${names[*]})の [[file]] がない" >&2
    return 1
  fi
  # 書いた結果が、check(複写と pin の照合)を通ること。
  if [[ "$changed" -gt 0 ]]; then
    check "$pin_file" || { echo "::error::sync の後に check が通らない(sync の不具合)" >&2; return 1; }
  fi
  echo "design-pin sync: $changed 件を書き換えた"
}

selftest() {
  local dir total=0 bad=0
  dir="$(mktemp -d)"
  trap 'rm -rf "$dir"' RETURN
  pushd "$dir" > /dev/null
  mkdir web
  printf ':root { --bg: #ffffff; }\n' > web/aero.tailwind.config.cjs
  local h c out code
  h="$(sha256sum web/aero.tailwind.config.cjs | cut -d' ' -f1)"
  c='0123456789abcdef0123456789abcdef01234567'
  mk() { printf '[[file]]\ncommit = "%s"\nname   = "%s"\nsha256 = "%s"\npath   = "%s"\n' "$1" "$2" "$3" "$4" > case.toml; }
  expect() { # 名前 期待する終了コード 出力に含まれるべき語
    local name="$1" want="$2" needle="$3"
    total=$((total + 1))
    set +e
    out="$(check case.toml 2>&1)"
    code=$?
    set -e
    if [[ "$code" == "$want" && "$out" == *"$needle"* ]]; then
      echo "ok   $name"
    else
      echo "FAIL $name (exit=$code, 期待 $want): $out" >&2
      bad=$((bad + 1))
    fi
  }
  mk "$c" "web/aero.tailwind.config.cjs" "$h" "web/aero.tailwind.config.cjs"
  expect "複写と pin が一致する" 0 ""
  mk "$c" "tokens/core.json" "$h" "web/aero.tailwind.config.cjs"
  expect "tokens/ の下の name" 0 ""
  mk "$c" "web/fonts/local-japanese.css" "$h" "web/aero.tailwind.config.cjs"
  expect "下位のディレクトリの name" 0 ""
  mk "$c" "ledger/surfaces.toml" "$h" "web/aero.tailwind.config.cjs"
  expect "ledger/ の下の name(面の台帳の複写)" 0 ""
  mk "$c" "aero.tailwind.config.cjs" "$h" "web/aero.tailwind.config.cjs"
  expect "旧形式の name(ファイル名だけ)は、複写が合っていても落ちる" 1 "旧形式(ファイル名だけ)"
  cp web/aero.tailwind.config.cjs web/tampered.css
  printf '/* 手で直した */\n' >> web/tampered.css
  mk "$c" "web/aero.tailwind.config.cjs" "$h" "web/tampered.css"
  expect "複写が手で直されている" 1 "sha256 が pin と違う"
  mk "main" "web/aero.tailwind.config.cjs" "$h" "web/aero.tailwind.config.cjs"
  expect "main への浮動した参照" 1 "浮動した参照は書けない"
  mk "${c:0:39}" "web/aero.tailwind.config.cjs" "$h" "web/aero.tailwind.config.cjs"
  expect "commit が 40 桁でない" 1 "40 桁の小文字 16 進でない"
  local bad_name
  for bad_name in "../README.md" "web/../README.md" "docs/adr/1.md" ".hidden" "web/.hidden" "web/" "/web/x.css" "web//x.css"; do
    mk "$c" "$bad_name" "$h" "web/aero.tailwind.config.cjs"
    expect "正本の中の相対パスでない name: $bad_name" 1 "正本の中の相対パス(web/…・tokens/…・ledger/…)でない"
  done
  mk "$c" "web/aero.tailwind.config.cjs" "ABC" "web/aero.tailwind.config.cjs"
  expect "sha256 の形が違う" 1 "64 桁の小文字 16 進でない"
  mk "$c" "web/aero.tailwind.config.cjs" "$h" "web/missing.css"
  expect "複写がない" 1 "複写 web/missing.css がない"
  printf 'title = "x"\n' > case.toml
  expect "[[file]] が 1 つもない" 1 "[[file]] が 1 つもない"
  printf '[[file]]\ncommit = "%s"\nname = "web/aero.tailwind.config.cjs"\n' "$c" > case.toml
  expect "欄が揃っていない" 1 "commit・name・sha256・path が揃っていない"
  # 1 枚だけの HTML の中の区間(begin・end)
  mkr() { printf '[[file]]\ncommit = "%s"\nname   = "web/aero.tailwind.config.cjs"\nsha256 = "%s"\npath   = "%s"\nbegin  = "%s"\nend    = "%s"\n' "$c" "$h" "$1" "$2" "$3" > case.toml; }
  b='design-pin:begin aero.tailwind.config.cjs'
  e='design-pin:end aero.tailwind.config.cjs'
  printf '<style>\n/* %s */\n:root { --bg: #ffffff; }\n/* %s */\n</style>\n' "$b" "$e" > web/page.html
  mkr "web/page.html" "$b" "$e"
  expect "区間が正本と一致する" 0 ""
  printf '<style>\n/* %s */\n:root { --bg: #fffffe; }\n/* %s */\n</style>\n' "$b" "$e" > web/page-tampered.html
  mkr "web/page-tampered.html" "$b" "$e"
  expect "区間が手で直されている" 1 "sha256 が pin と違う"
  printf '<style>\n/* %s */\n:root { --bg: #ffffff; }\n/* %s */\n:root { --x: 1; }\n</style>\n' "$b" "$e" > web/page-outside.html
  mkr "web/page-outside.html" "$b" "$e"
  expect "区間の外の変更は、区間の固定に触れない" 0 ""
  printf '[[file]]\ncommit = "%s"\nname = "web/aero.tailwind.config.cjs"\nsha256 = "%s"\npath = "web/page.html"\nbegin = "%s"\n' "$c" "$h" "$b" > case.toml
  expect "begin だけで end がない" 1 "両方書くか、どちらも書かない"
  printf '<style>\n:root { --bg: #ffffff; }\n/* %s */\n</style>\n' "$e" > web/page-nobegin.html
  mkr "web/page-nobegin.html" "$b" "$e"
  expect "begin の印がない" 1 "begin($b)を含む行が 0 行"
  printf '<style>\n/* %s */\n:root { --bg: #ffffff; }\n/* %s */\n/* %s */\n</style>\n' "$b" "$e" "$e" > web/page-dup.html
  mkr "web/page-dup.html" "$b" "$e"
  expect "end の印が 2 行ある" 1 "end($e)を含む行が 2 行"
  printf '<style>\n/* %s */\n/* %s */\n:root { --bg: #ffffff; }\n</style>\n' "$e" "$b" > web/page-order.html
  mkr "web/page-order.html" "$b" "$e"
  expect "end が begin より前にある" 1 "end($e)が begin($b)より前にある"
  rm -f case.toml
  expect "pin のファイルがない" 1 "pin のファイル"
  popd > /dev/null
  # sync: 正本の変更を、複写と pin に 1 本で反映する。
  sync_selftest
  [[ "$sync_bad" -eq 0 ]] || bad=$((bad + sync_bad))
  total=$((total + sync_total))
  echo "design-pin --selftest: $((total - bad))/$total"
  [[ "$bad" -eq 0 ]]
}

sync_total=0
sync_bad=0
sync_selftest() {
  local dir out code
  dir="$(mktemp -d)"
  pushd "$dir" > /dev/null
  git init -q -b scratch .
  git config core.hooksPath /dev/null
  git config user.email t@example.com
  git config user.name t
  git config commit.gpgsign false
  mkdir -p src/web out
  printf ':root { --bg: #ffffff; }\n' > src/web/aero.tailwind.config.cjs
  printf 'a { color: red; }\n' > src/web/behavior.js
  git add -A
  git commit -q -m one
  local c1 b e
  c1="$(git rev-parse HEAD)"
  b='design-pin:begin aero.tailwind.config.cjs'
  e='design-pin:end aero.tailwind.config.cjs'
  printf '<style>\n/* %s */\n:root { --bg: #000000; }\n/* %s */\n:root { --x: 1; }\n</style>\n' "$b" "$e" > out/page.html
  printf 'old\n' > out/behavior.js
  cat > pin.toml <<TOML
# コメントは残る
[[file]]
commit = "0123456789abcdef0123456789abcdef01234567"
name   = "web/aero.tailwind.config.cjs"
sha256 = "$(printf 'x' | sha256sum | cut -d' ' -f1)"
path   = "out/page.html"
begin  = "$b"
end    = "$e"

[[file]]
commit = "0123456789abcdef0123456789abcdef01234567"
name   = "web/behavior.js"
sha256 = "$(printf 'y' | sha256sum | cut -d' ' -f1)"
path   = "out/behavior.js"
TOML
  sexpect() { # 名前 期待する終了コード 出力に含まれるべき語 コマンド...
    local name="$1" want="$2" needle="$3"
    shift 3
    sync_total=$((sync_total + 1))
    set +e
    out="$("$@" 2>&1)"
    code=$?
    set -e
    if [[ "$code" == "$want" && "$out" == *"$needle"* ]]; then
      echo "ok   $name"
    else
      echo "FAIL $name (exit=$code, 期待 $want): $out" >&2
      sync_bad=$((sync_bad + 1))
    fi
  }
  sexpect "sync: 古い複写と pin を、正本に合わせる" 0 "2 件を書き換えた" sync --pin pin.toml --source-dir src
  sexpect "sync: 書いた後の check が通る" 0 "" check pin.toml
  sync_total=$((sync_total + 1))
  if grep -q '^# コメントは残る' pin.toml && grep -q "commit = \"$c1\"" pin.toml && grep -q '^name   = "web/aero.tailwind.config.cjs"' pin.toml; then
    echo "ok   sync: pin のコメントと桁揃えが残り、commit が上がる"
  else
    echo "FAIL sync: pin のコメント・桁揃え・commit が崩れた" >&2
    sync_bad=$((sync_bad + 1))
  fi
  sync_total=$((sync_total + 1))
  if [[ "$(grep -c -- '--x: 1' out/page.html)" == 1 && "$(grep -c -- '--bg: #000000' out/page.html)" == 0 && "$(grep -c -- '--bg: #ffffff' out/page.html)" == 1 ]]; then
    echo "ok   sync: 区間だけを書き換え、区間の外は触れない"
  else
    echo "FAIL sync: 区間の書き換えが崩れた" >&2
    sync_bad=$((sync_bad + 1))
  fi
  cp pin.toml pin.before
  cp out/page.html page.before
  sexpect "sync: 一致していれば何も書かない(冪等)" 0 "0 件を書き換えた" sync --pin pin.toml --source-dir src
  sync_total=$((sync_total + 1))
  if cmp -s pin.toml pin.before && cmp -s out/page.html page.before; then echo "ok   sync: 2 回目はファイルが変わらない"; else echo "FAIL sync: 2 回目でファイルが変わった" >&2; sync_bad=$((sync_bad + 1)); fi
  printf ':root { --bg: #123456; }\n' > src/web/aero.tailwind.config.cjs
  sexpect "sync: 正本が未コミットなら失敗する" 1 "commit していない変更がある" sync --pin pin.toml --source-dir src
  git add -A
  git commit -q -m two
  local c2
  c2="$(git rev-parse HEAD)"
  sexpect "sync: name を渡すと、その項目だけ同期する" 0 "1 件を書き換えた" sync --pin pin.toml --source-dir src web/aero.tailwind.config.cjs
  sync_total=$((sync_total + 1))
  if grep -q "commit = \"$c2\"" pin.toml && grep -q "commit = \"$c1\"" pin.toml; then echo "ok   sync: 同期した項目だけ commit が上がる"; else echo "FAIL sync: commit の上がり方が違う" >&2; sync_bad=$((sync_bad + 1)); fi
  sexpect "sync: ない name は失敗する" 1 "の [[file]] がない" sync --pin pin.toml --source-dir src web/nope.css
  sexpect "sync: --source-dir がなければ失敗する" 2 "--source-dir に、正本" sync --pin pin.toml
  sexpect "sync: 手元にない --commit は失敗する" 1 "正本の checkout(src)にない" sync --pin pin.toml --source-dir src --commit 0123456789abcdef0123456789abcdef01234567 web/aero.tailwind.config.cjs
  cat > old.toml <<TOML
[[file]]
commit = "$c1"
name   = "behavior.js"
sha256 = "$(printf 'y' | sha256sum | cut -d' ' -f1)"
path   = "out/behavior.js"
TOML
  sexpect "sync: 旧形式の name は書き換えない" 1 "は旧形式" sync --pin old.toml --source-dir src
  sexpect "sync: --commit が正本と違う内容なら失敗する" 1 "いまの正本と違う内容" sync --pin pin.toml --source-dir src --commit "$c1" web/aero.tailwind.config.cjs
  rm -f out/page.html.orig
  printf '<style>\n:root { --bg: #000000; }\n</style>\n' > out/page.html
  printf ':root { --bg: #abcdef; }\n' > src/web/aero.tailwind.config.cjs
  git add -A
  git commit -q -m three
  sexpect "sync: 区間の印がない複写は失敗する" 1 "印の行が、それぞれ 1 行ずつない" sync --pin pin.toml --source-dir src web/aero.tailwind.config.cjs
  popd > /dev/null
  rm -rf "$dir"
}

if [[ "${1:-}" == "--selftest" ]]; then
  selftest
elif [[ "${1:-}" == "sync" ]]; then
  shift
  sync "$@"
else
  check "${PIN_FILE:-design-pin.toml}"
fi

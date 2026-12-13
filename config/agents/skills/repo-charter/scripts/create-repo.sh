#!/usr/bin/env bash
# create-repo.sh — repo-charter §8 を 1 本にまとめた、新規リポジトリ作成の入口。
#
# 名前の閉語彙チェック(§1)→ `gh repo create` → `gh repo edit --add-topic` →
# 型別の governance 播種。素の `gh repo create` は repo-create-guard が deny する
# (docs/agents/repo-create-guard.md)。guard が強制したいのは「手順に載せること」
# なので、手順そのものを実行するこのスクリプトを正規の入口にする。guard は Bash の
# コマンド文字列しか見ないため、このスクリプト内の `gh repo create` は deny に
# 当たらず、バイパス用の環境変数は不要(#754。rulesets-write-guard に対する
# apply-rulesets と同じ形、#707)。
set -euo pipefail

SELF="$(realpath "${BASH_SOURCE[0]}")"
GH="${CREATE_REPO_GH_BIN:-gh}"
GIT="${CREATE_REPO_GIT_BIN:-git}"
SKILLS_DIR="${CREATE_REPO_SKILLS_DIR:-$HOME/.claude/skills}"
AUDIT_DIR="${GITHUB_AUDIT_CONFIG_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/github-audit}"

usage() {
  cat <<'EOF'
usage: create-repo.sh --owner OWNER --repo REPO --description TEXT
                      --topic TOPIC [--topic TOPIC ...]
                      [--public] [--type rust|typst|astro|core --dest PATH]
                      [--plan auto|free|paid] [--dry-run] [-- <seed.sh に渡すオプション>]
       create-repo.sh --selftest

  --description   charter の目的 1 文(≤120 字)。README の H1 直後の段落と一字一句同じにする
  --repo          命名クラスは名前から決まる(ADR-1930): pj-… は pj、FQDN 形は site、
                  ハイフン複合は descriptive(末尾の種別語が descriptive-species.tsv にあること)、
                  1 語は codename の登録一覧にあれば codename、なければ coined。
                  命名クラスのトピック(naming-*)は付けない
  --topic         技術領域・ドメインを表す topic(最低 1 つ)
  --type          governance の型。rust/typst/astro は各 seed.sh、core は apply-repo-settings.sh
                  + copy-files.sh。--type を付けたら --dest(ローカルの checkout)も必要
  --public        公開リポジトリにする(既定は --private)
  --plan          所有者のプラン(既定 auto = gh api で検出)。非公開かつ free のとき、
                  トピック plan-free-private を播く(自動マージ・rulesets が使えない環境の
                  宣言。github-audit と CI の検査がこれを読む。docs/agents/free-plan-declaration.md)
  --dry-run       gh を呼ばず、検査の結果と、走らせるコマンドを表示する
EOF
}

die() {
  echo "create-repo.sh: $*" >&2
  exit 2
}

# ---- 所有者のプラン検出(docs/agents/free-plan-declaration.md) -----------------

# $1=owner -> free | paid | unknown(標準出力)。組織は /orgs、ユーザーは /users の
# `.plan.name`。他人のユーザーアカウントのプランは API が返さない(unknown)。
detect_plan() {
  local owner="$1" name=""
  name="$("$GH" api "/orgs/$owner" --jq '.plan.name' 2> /dev/null)" || name=""
  case "$name" in "" | null) name="$("$GH" api "/users/$owner" --jq '.plan.name' 2> /dev/null)" || name="" ;; esac
  case "$name" in
    free) echo free ;;
    "" | null) echo unknown ;;
    *) echo paid ;;
  esac
}

# ---- 閉語彙チェック(repo-charter §1、ADR-0020 / ADR-0026) ---------------

# TSV(`#` 始まりと空行を除く)の第 1 列に $1 があるか。ファイルがなければ偽。
tsv_has() {
  local key="$1" file="$2"
  [ -f "$file" ] || return 1
  awk -F'\t' -v k="$key" '!/^#/ && NF && $1 == k { found = 1 } END { exit !found }' "$file"
}

# 名前から命名クラスを導く(github-audit の `derive_class` と同じ規則、ADR-1930)。
# 標準出力にクラス名、どの形にも当たらなければ空。
derive_class() {
  local repo="$1"
  if [[ "$repo" =~ ^pj-[a-z0-9]+(-[a-z0-9]+)*$ ]]; then
    echo naming-pj
  elif [[ "$repo" =~ ^[a-z0-9]+(\.[a-z0-9]+)+$ ]]; then
    echo naming-site
  elif [[ "$repo" =~ ^[a-z0-9]+(-[a-z0-9]+)+$ ]]; then
    echo naming-descriptive
  elif [[ "$repo" =~ ^[a-z0-9]+$ ]]; then
    if tsv_has "$repo" "$AUDIT_DIR/codename-registry.tsv" \
      || tsv_has "$repo" "$AUDIT_DIR/codename-registry.local.tsv"; then
      echo naming-codename
    else
      echo naming-coined
    fi
  fi
}

# 名前が閉語彙に合うかを確かめ、導いたクラスを標準出力に返す。合わなければ die。
vocab_check() {
  local repo="$1" class
  class="$(derive_class "$repo")"
  case "$class" in
    naming-descriptive)
      tsv_has "${repo##*-}" "$AUDIT_DIR/descriptive-species.tsv" \
        || die "種別語 '${repo##*-}' が descriptive-species.tsv にありません。完了し得る行為を表す語なら pj-<名前> へ、恒久的な器の語なら先にそのファイルの改訂 PR を立ててください"
      ;;
    naming-site)
      tsv_has "$repo" "$AUDIT_DIR/site-domains.tsv" \
        || tsv_has "$repo" "$AUDIT_DIR/site-domains.local.tsv" \
        || die "ドメイン '$repo' が site-domains に未登録です"
      ;;
    naming-pj | naming-codename | naming-coined) ;;
    *) die "名前 '$repo' はどの命名クラスの形にも当たりません(小文字・数字の 1 語、ハイフン区切り、pj-…、FQDN のどれか)" ;;
  esac
  echo "$class"
}

# ---- 実行 -------------------------------------------------------------------

# 作業先にルートコミットを作る(--type core)。作業先が git の作業ツリーでなければ `git init -b main`、origin がなければ
# https の URL で追加し、播種したファイルを 1 つのコミットにする(署名は、利用者の git の設定どおり)。
# コミットが既にあれば何もしない(続きから進める)。push は、資格情報が必要なので案内だけにする。
# https にするのは、SSH の URL で追加すると、鍵のない環境で push が publickey で失敗したため(F57、2026-11-15)。
# main への直コミットは、HEAD が未生成の間だけ pre-commit が通す(config/git/hooks/pre-commit)ので、
# `GIT_ALLOW_MAIN_COMMIT` の前置は不要。
root_commit() {
  local dest="$1" slug="$2"
  local url="https://github.com/$slug.git"
  if ! $DRY && "$GIT" -C "$dest" rev-parse --verify --quiet HEAD > /dev/null 2>&1; then
    echo "skip: $dest には既にコミットがあります(根コミットは作りません)"
    return 0
  fi
  if $DRY || ! "$GIT" -C "$dest" rev-parse --git-dir > /dev/null 2>&1; then
    run "$GIT" -C "$dest" init -b main
  fi
  if $DRY || ! "$GIT" -C "$dest" remote get-url origin > /dev/null 2>&1; then
    run "$GIT" -C "$dest" remote add origin "$url"
  else
    echo "note: origin は既にあります。https でなければ直してください: git -C $dest remote set-url origin $url"
  fi
  run "$GIT" -C "$dest" add -A
  run "$GIT" -C "$dest" commit -m "chore: seed repository governance files"
  echo "next: $dest で push してください: git -C $dest push -u origin main(コミットは作成済みです)"
}

DRY=false
run() {
  if $DRY; then
    printf '+'
    printf ' %q' "$@"
    printf '\n'
  else
    "$@"
  fi
}

main() {
  local owner="" repo="" desc="" class="" type="" dest="" visibility="--private" plan="auto"
  local -a topics=() passthrough=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --owner) owner="${2:?}"; shift 2 ;;
      --repo) repo="${2:?}"; shift 2 ;;
      --description) desc="${2:?}"; shift 2 ;;
      --topic) topics+=("${2:?}"); shift 2 ;;
      --type) type="${2:?}"; shift 2 ;;
      --dest) dest="${2:?}"; shift 2 ;;
      --public) visibility="--public"; shift ;;
      --plan) plan="${2:?}"; shift 2 ;;
      --dry-run) DRY=true; shift ;;
      -h | --help) usage; exit 0 ;;
      --) shift; passthrough=("$@"); break ;;
      *) usage >&2; die "不明な引数: $1" ;;
    esac
  done

  [ -n "$owner" ] && [ -n "$repo" ] && [ -n "$desc" ] \
    || { usage >&2; die "--owner / --repo / --description は必須です"; }
  [ "${#desc}" -le 120 ] || die "--description は 120 字以内です(${#desc} 字)"
  [ "${#topics[@]}" -ge 1 ] || die "--topic が最低 1 つ必要です(技術領域・ドメイン)"
  case "$type" in
    "" | rust | typst | astro | core) ;;
    *) die "--type は rust | typst | astro | core のどれかです: $type" ;;
  esac
  case "$plan" in
    auto | free | paid) ;;
    *) die "--plan は auto | free | paid のどれかです: $plan" ;;
  esac
  { [ -z "$type" ] || [ -n "$dest" ]; } || die "--type を付けるときは --dest(ローカルの checkout)も必要です"

  class="$(vocab_check "$repo")"
  echo "ok: 閉語彙チェック($class: $repo)"

  local slug="$owner/$repo"
  if ! $DRY && "$GH" repo view "$slug" > /dev/null 2>&1; then
    echo "skip: $slug は既に存在します(作成を飛ばして続きから進めます)"
  else
    run "$GH" repo create "$slug" "$visibility" --description "$desc"
  fi

  # 所有者のプラン。非公開かつ free のときだけ宣言トピックを播く(公開リポジトリは
  # 無料プランでも自動マージ・rulesets を使える)。--dry-run は gh を呼ばないので、
  # --plan の明示がなければ検出しない。
  local plan_free_private=false
  if [ "$plan" = auto ]; then
    if $DRY; then plan=unknown; else plan="$(detect_plan "$owner")"; fi
  fi
  if [ "$visibility" = "--private" ] && [ "$plan" = free ]; then
    plan_free_private=true
    echo "note: $owner は無料プラン・$slug は非公開 — 自動マージと rulesets が使えないので plan-free-private を宣言します(docs/agents/free-plan-declaration.md)"
  elif [ "$plan" = unknown ]; then
    echo "note: $owner のプランを検出できませんでした。無料プランの非公開リポジトリなら --plan free を付けて同じコマンドを再実行してください(作成は飛ばされます)"
  fi

  local -a edit=("$GH" repo edit "$slug")
  ! $plan_free_private || edit+=(--add-topic plan-free-private)
  local t
  for t in "${topics[@]}"; do edit+=(--add-topic "$t"); done
  run "${edit[@]}"

  case "$type" in
    "") echo "note: --type 無し — governance の播種は行いません(repo-charter §8 を参照)" ;;
    rust | typst | astro)
      local profile="$type"
      [ "$type" != astro ] || profile="astro-site"
      run "$SKILLS_DIR/repo-governance/$profile/scripts/seed.sh" --owner "$owner" --repo "$repo" --dest "$dest" "${passthrough[@]}"
      ! $plan_free_private || echo "note: rulesets は適用できません(無料プランの非公開)。seed.sh が rulesets の適用で失敗しても想定内です。Team に切り替えるときの手順: docs/agents/free-plan-declaration.md"
      ;;
    core)
      run "$SKILLS_DIR/repo-governance-common/scripts/apply-repo-settings.sh" --owner "$owner" --repo "$repo"
      run "$SKILLS_DIR/repo-governance-common/scripts/copy-files.sh" --owner "$owner" --repo "$repo" --dest "$dest"
      root_commit "$dest" "$slug"
      echo "next: push してから、"
      if $plan_free_private; then
        echo "      rulesets は適用できません(無料プランの非公開)。宣言ファイル(.github/rulesets/*.json)は Team 切替用に残ります。"
        echo "      Team に切り替えるときの手順: docs/agents/free-plan-declaration.md"
      else
        echo "      apply-rulesets.sh $slug --from-dir $dest/.github/rulesets --unverified-contexts"
      fi
      ;;
  esac
  echo "next: 'github-audit charters naming' が $slug で ok になることを確かめる(repo-charter §9)"
}

# ---- --selftest -------------------------------------------------------------

selftest() {
  local fails=0 tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN
  mkdir -p "$tmp/audit" "$tmp/skills/repo-governance-common/scripts" "$tmp/skills/repo-governance/rust/scripts"
  printf '# c\nacme\tdesc\t2026-01-01\n' > "$tmp/audit/codename-registry.tsv"
  printf 'priv\tdesc\t2026-01-01\n' > "$tmp/audit/codename-registry.local.tsv"
  printf '# s\narchive\t器\ncards\t集合\n' > "$tmp/audit/descriptive-species.tsv"
  printf 'example.org\tx\n' > "$tmp/audit/site-domains.tsv"
  cat > "$tmp/gh" <<'STUB'
#!/usr/bin/env bash
printf 'gh %s\n' "$*" >> "$STUB_LOG"
[ "$1 $2" = "repo view" ] && exit "${STUB_VIEW_RC:-1}"
[ "$1" = api ] && { [ -z "${STUB_PLAN:-}" ] || printf '%s\n' "$STUB_PLAN"; exit 0; }
exit 0
STUB
  local s
  for s in repo-governance-common/scripts/apply-repo-settings.sh repo-governance-common/scripts/copy-files.sh repo-governance/rust/scripts/seed.sh; do
    printf '#!/usr/bin/env bash\nprintf "%s %%s\\n" "$*" >> "$STUB_LOG"\n' "$(basename "$s")" > "$tmp/skills/$s"
  done
  # git: 呼び出しを記録する。STUB_GIT_REPO_RC は `rev-parse --git-dir`(作業ツリーか)、STUB_GIT_HEAD_RC は
  # `rev-parse --verify HEAD`(コミットがあるか)の終了コード(既定は、どちらもない = 1)。origin はない。
  cat > "$tmp/git" <<'STUB'
#!/usr/bin/env bash
printf 'git %s\n' "$*" >> "$STUB_LOG"
case "$*" in
  *"rev-parse --git-dir"*) exit "${STUB_GIT_REPO_RC:-1}" ;;
  *"rev-parse --verify"*) exit "${STUB_GIT_HEAD_RC:-1}" ;;
  *"remote get-url"*) exit 1 ;;
esac
exit 0
STUB
  chmod +x "$tmp/gh" "$tmp/git" "$tmp"/skills/*/scripts/*.sh "$tmp"/skills/repo-governance/*/scripts/*.sh

  # case <name> <want-rc> <log-pattern | !log-pattern | -> <args…>
  case_run() {
    local name="$1" want_rc="$2" want_log="$3"
    shift 3
    : > "$tmp/log"
    local rc=0
    STUB_LOG="$tmp/log" CREATE_REPO_GH_BIN="$tmp/gh" CREATE_REPO_GIT_BIN="$tmp/git" CREATE_REPO_SKILLS_DIR="$tmp/skills" \
      GITHUB_AUDIT_CONFIG_DIR="$tmp/audit" bash "$SELF" "$@" > "$tmp/out" 2>&1 || rc=$?
    local ok=true
    [ "$rc" = "$want_rc" ] || ok=false
    case "$want_log" in
      -) ;;
      '!'*) if grep -q -- "${want_log#!}" "$tmp/log"; then ok=false; fi ;;
      *) grep -q -- "$want_log" "$tmp/log" || ok=false ;;
    esac
    if $ok; then
      echo "ok   $name"
    else
      echo "FAIL $name (rc=$rc)"
      sed 's/^/     /' "$tmp/out"
      fails=$((fails + 1))
    fi
  }

  local base=(--owner o --description "目的" --topic cli)
  case_run "codename (PUBLIC registry)" 0 "gh repo create o/acme" --repo acme "${base[@]}"
  case_run "codename (PRIVATE local registry)" 0 "gh repo create o/priv" --repo priv "${base[@]}"
  case_run "unregistered single word is coined" 0 "gh repo create o/zzz" --repo zzz "${base[@]}"
  case_run "no naming-* topic is added" 0 "!add-topic naming-" --repo acme "${base[@]}"
  case_run "unclassifiable name refused" 2 "!gh repo" --repo Foo_Bar "${base[@]}"
  case_run "descriptive: species ok" 0 "gh repo create o/foo-cards" --repo foo-cards "${base[@]}"
  case_run "descriptive: unknown species refused" 2 "!gh repo" --repo foo-cleanup "${base[@]}"
  case_run "pj ok" 0 "gh repo create o/pj-x" --repo pj-x "${base[@]}"
  case_run "pj compound skips the species check" 0 "gh repo create o/pj-foo-cleanup" --repo pj-foo-cleanup "${base[@]}"
  case_run "site registered" 0 "gh repo create o/example.org" --repo example.org "${base[@]}"
  case_run "topic is required" 2 "!gh repo" --repo acme --owner o --description d
  case_run "core: settings then files" 0 "apply-repo-settings.sh --owner o --repo acme" --repo acme --type core --dest "$tmp" "${base[@]}"
  case_run "rust: seed.sh gets passthrough" 0 "seed.sh --owner o --repo acme --dest $tmp --canonical-crate c" \
    --repo acme --type rust --dest "$tmp" "${base[@]}" -- --canonical-crate c
  # F57: --type core は、根コミットまで作る(git init → https の origin → add → commit)。コミットがあれば作らない。
  case_run "core: root commit with https origin" 0 "git -C $tmp commit -m chore: seed" --repo acme --type core --dest "$tmp" "${base[@]}"
  case_run "core: git init when the dest is not a work tree" 0 "git -C $tmp init -b main" --repo acme --type core --dest "$tmp" "${base[@]}"
  case_run "core: origin is https" 0 "remote add origin https://github.com/o/acme.git" --repo acme --type core --dest "$tmp" "${base[@]}"
  STUB_GIT_REPO_RC=0 STUB_GIT_HEAD_RC=0 case_run "core: an existing commit is left alone" 0 "!commit -m" --repo acme --type core --dest "$tmp" "${base[@]}"
  STUB_GIT_REPO_RC=0 case_run "core: no git init inside a work tree" 0 "!git -C $tmp init" --repo acme --type core --dest "$tmp" "${base[@]}"
  case_run "--type needs --dest" 2 "!gh repo" --repo acme --type core "${base[@]}"
  case_run "dry-run calls no gh" 0 "!gh repo" --repo acme --dry-run "${base[@]}"

  # 所有者のプラン(docs/agents/free-plan-declaration.md): 非公開かつ free のときだけ
  # plan-free-private を播く。
  STUB_PLAN=free case_run "plan free + private: plan-free-private is added" 0 "add-topic plan-free-private" \
    --repo acme "${base[@]}"
  STUB_PLAN=team case_run "plan paid + private: no plan-free-private" 0 "!plan-free-private" \
    --repo acme "${base[@]}"
  STUB_PLAN=free case_run "plan free + public: no plan-free-private" 0 "!plan-free-private" \
    --repo acme --public "${base[@]}"
  case_run "plan undetectable: no plan-free-private, still created" 0 "gh repo create o/acme" \
    --repo acme "${base[@]}"
  case_run "--plan free overrides detection" 0 "add-topic plan-free-private" \
    --repo acme --plan free "${base[@]}"
  case_run "--plan paid overrides detection" 0 "!plan-free-private" \
    --repo acme --plan paid "${base[@]}"
  case_run "--plan rejects an unknown value" 2 "!gh repo" --repo acme --plan gold "${base[@]}"
  case_run "dry-run with --plan free still declares (no gh call to detect)" 0 "!gh api" \
    --repo acme --plan free --dry-run "${base[@]}"
  STUB_PLAN=free case_run "core + free: settings still applied" 0 "apply-repo-settings.sh --owner o --repo acme" \
    --repo acme --type core --dest "$tmp" "${base[@]}"
  if STUB_PLAN=free STUB_LOG="$tmp/log" CREATE_REPO_GH_BIN="$tmp/gh" CREATE_REPO_GIT_BIN="$tmp/git" CREATE_REPO_SKILLS_DIR="$tmp/skills" \
    GITHUB_AUDIT_CONFIG_DIR="$tmp/audit" bash "$SELF" --repo acme --type core --dest "$tmp" "${base[@]}" 2>&1 \
    | grep -q "apply-rulesets.sh"; then
    echo "FAIL core + free: next: must not suggest apply-rulesets.sh"
    fails=$((fails + 1))
  else
    echo "ok   core + free: next: does not suggest apply-rulesets.sh"
  fi

  # 既存リポジトリ(gh repo view が成功)では作成を飛ばし、topic の反映へ進む
  : > "$tmp/log"
  STUB_VIEW_RC=0 STUB_LOG="$tmp/log" CREATE_REPO_GH_BIN="$tmp/gh" CREATE_REPO_GIT_BIN="$tmp/git" CREATE_REPO_SKILLS_DIR="$tmp/skills" \
    GITHUB_AUDIT_CONFIG_DIR="$tmp/audit" bash "$SELF" --repo acme "${base[@]}" > /dev/null 2>&1 || true
  if ! grep -q "gh repo create" "$tmp/log" && grep -q "gh repo edit o/acme" "$tmp/log"; then
    echo "ok   existing repo: create skipped, topics still applied"
  else
    echo "FAIL existing repo: create skipped, topics still applied"
    fails=$((fails + 1))
  fi

  if [ "$fails" -eq 0 ]; then
    echo "selftest: all ok"
  else
    echo "selftest: $fails failed"
    return 1
  fi
}

case "${1:-}" in
  --selftest) selftest ;;
  *) main "$@" ;;
esac

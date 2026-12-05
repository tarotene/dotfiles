# Check the deployed artifacts, including overlays and executable helpers.
{
  pkgs,
  lib,
  files,
}:
let
  sourceRoot = ../../config/agents/skills;
  names = builtins.filter (name: builtins.pathExists (sourceRoot + "/${name}/SKILL.md")) (
    builtins.attrNames (builtins.readDir sourceRoot)
  );
  shared = builtins.filter (name: name != "browser-login-handoff") names;
  # 入口と知識の 2 層(ADR-1400)。手で打つ入口の名前は `my-` で始める(home/modules/agents.nix と同じ)。
  entryPrefix = "my-";
  entryNames = builtins.filter (name: lib.hasPrefix entryPrefix name) names;
  # 第三者のスキル(docs/agents/impeccable.md)。`config/agents/skills` の外から flake の入力で配るので、
  # `names` に含めない。配布先の集合には、名指しで追加する(追加忘れ・紛れ込みの両方をここで失敗させる)。
  thirdParty = [ "impeccable" ];
  entries = lib.filterAttrs (
    path: _: lib.hasPrefix ".claude/skills/" path || lib.hasPrefix ".agents/skills/" path
  ) files;
  expected =
    map (name: ".claude/skills/${name}") (names ++ [ "repo-governance-common" ] ++ thirdParty)
    ++ map (name: ".agents/skills/${name}") (shared ++ [ "repo-governance-common" ] ++ thirdParty);
in
# スキルの本数は、source の readDir から導いた集合(`names`)の長さで、固定値を持たない
# (追加するたびに手で更新する値は、同じ集合を数えるだけの循環した検査だった)。ここで見るのは
# 意図の側: Codex・Copilot へ配らないスキルは `browser-login-handoff` の 1 本だけ。
assert builtins.length shared == builtins.length names - 1;
assert builtins.length names > 0;
# 接頭辞の付け間違いで入口が 0 本になると、`/` の一覧から全スキルが消える。
assert builtins.length entryNames > 0;
assert
  lib.sort builtins.lessThan (builtins.attrNames entries) == lib.sort builtins.lessThan expected;
assert lib.all (entry: !entry.recursive && !entry.force) (builtins.attrValues entries);
pkgs.runCommand "agent-skills" { } (
  lib.concatMapStringsSep "\n" (path: ''
    mkdir -p "$(dirname "$out/${path}")"
    ln -s ${entries.${path}.source} "$out/${path}"
  '') expected
  + ''
    for root in "$out/.claude/skills" "$out/.agents/skills"; do
      case "$root" in
        */.claude/skills) claude=1 ;;
        *) claude=0 ;;
      esac
      for dir in "$root"/*; do
        test -L "$dir"
        test -z "$(find -L "$dir" -type l -print -quit)"
        name=$(basename "$dir")
        # 第三者のスキルは、`/` の一覧から隠さない(upstream の名前と frontmatter のまま使う)。
        # hook・plugin の宣言を持ち込まないこと(スキルの配布は、ディレクトリだけ)と、
        # 配備した検出器の起動口(ランチャー)が実行できることを見る。
        case "$name" in
          ${lib.concatStringsSep "|" thirdParty})
            test -f "$dir/SKILL.md"
            test "$(sed -n 's/^name: //p' "$dir/SKILL.md" | head -n 1)" = "$name"
            if [ "$claude" = 1 ]; then
              grep -q '^user-invocable: true$' "$dir/SKILL.md"
              # Claude does not start it on its own (the person calls `/impeccable`): exactly one such line, in the frontmatter.
              test "$(grep -c '^disable-model-invocation: true$' "$dir/SKILL.md")" -eq 1
            else
              test "$(grep -c '^user-invocable:' "$dir/SKILL.md" || true)" -eq 0
            fi
            test -x "$dir/scripts/impeccable"
            test -f "$dir/scripts/engine-checksums.txt"
            test ! -e "$dir/hooks"
            test ! -e "$dir/hooks.json"
            continue
            ;;
        esac
        # 入口でないスキルは、Claude の `/` の一覧から隠す。Codex 用の配布には追加しない。
        hide=0
        if [ "$claude" = 1 ] && [[ $name != ${entryPrefix}* ]] && [ "$name" != repo-governance-common ]; then hide=1; fi
        if [ "$name" != repo-governance-common ]; then
          test -f "$dir/SKILL.md"
          test ! -L "$dir/SKILL.md"
          marked=$(grep -c '^user-invocable:' "$dir/SKILL.md" || true)
          test "$marked" -eq "$hide"
        fi
        # Antigravity CLI は `~/.agents/skills` を自動で発見する(agy 1.5.16 の changelog)。frontmatter の
        # `name` がディレクトリ名と同じで、`description` が空でない skill だけが読まれる(agy 同梱の
        # `agy-customizations/docs/skills.md`)ので、`.agents` 側の複写で、その条件を満たすことを見る。
        if [ "$claude" = 0 ] && [ "$name" != repo-governance-common ]; then
          test "$(sed -n 1p "$dir/SKILL.md")" = "---"
          test "$(awk 'NR > 1 && /^---$/ { exit } /^name:/ { sub(/^name: */, ""); print; exit }' "$dir/SKILL.md")" = "$name"
          awk 'NR > 1 && /^---$/ { exit } /^description:/ { d = 1; v = $0; sub(/^description: */, "", v); if (v != "" && v != ">-" && v != ">" && v != "|") ok = 1; next } d && /^  +[^ ]/ { ok = 1 } END { exit ok ? 0 : 1 }' "$dir/SKILL.md"
        fi
        # Every source resource survives byte-for-byte, with its execute bit.
        while IFS= read -r -d $'\0' file; do
          relative="''${file#${sourceRoot}/$name/}"
          if [ "$relative" = SKILL.md ] && [ "$hide" = 1 ]; then
            # 隠したスキルの SKILL.md は、2 行目の 1 行を除いて元と同じ。
            test "$(sed -n 2p "$dir/SKILL.md")" = "user-invocable: false"
            sed 2d "$dir/SKILL.md" | cmp - "$file"
          else
            cmp "$file" "$dir/$relative"
          fi
          if [ -x "$file" ]; then test -x "$dir/$relative"; fi
        done < <(find -L "${sourceRoot}/$name" -type f -print0)
      done
      for profile in rust typst astro-site; do
        for script in setup-hooks.sh apply-repo-settings.sh; do
          test -x "$root/repo-governance/$profile/scripts/$script"
          cmp "$root/repo-governance/$profile/scripts/$script" "${sourceRoot}/repo-governance-common/scripts/$script"
        done
        for rule in ${sourceRoot}/repo-governance-common/templates/.github/rulesets/*.json; do
          relative="$profile/templates/.github/rulesets/$(basename "$rule")"
          if [ -e "${sourceRoot}/repo-governance/$relative" ]; then
            cmp "$root/repo-governance/$relative" "${sourceRoot}/repo-governance/$relative"
          else
            cmp "$root/repo-governance/$relative" "$rule"
          fi
        done
      done
      # The former per-language skills stay as entries that carry no resources.
      for name in rust-repo-governance typst-repo-governance astro-site-governance; do
        test "$(find -L "$root/$name" -type f | wc -l)" -eq 1
      done
      for name in pr-description venue-search inbox-adjudication; do
        cmp "$root/$name/reference/browser-operations.md" ${../../config/agents/reference/browser-operations.md}
      done
      for name in pr-description inbox-adjudication stacked-pr github-audit-triage repo-governance; do
        cmp "$root/$name/reference/ci-failures.md" "${sourceRoot}/repo-governance-common/reference/ci-failures.md"
      done
    done
    cmp "$out/.claude/skills/browser-login-handoff/reference/browser-operations.md" ${../../config/agents/reference/browser-operations.md}
  ''
)

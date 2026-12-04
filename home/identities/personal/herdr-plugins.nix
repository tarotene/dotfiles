# 個人のアイデンティティだけに入れる herdr のプラグイン(仕組みは
# home/modules/herdr-plugins.nix、運用は docs/operations.md「Herdr plugins」)。
{
  dotfiles.herdr.plugins = [
    {
      # エージェントの diff を横のペインで読み、行コメントをエージェントの入力欄へ戻す。
      # 開閉のキーは config/herdr/config.toml(prefix+alt+r)。build は同じタグのリリース
      # にある静的バイナリ(musl)を SHA-256 で照合して置くだけ(herdr/install.sh)。
      id = "persiyanov.reviewr";
      source = "persiyanov/herdr-reviewr";
      # v0.52.2(2026-11-15)のリリースコミット。更新は ref を新しい SHA に上げて switch する。
      ref = "bb71050caa5d3a0b1a414527783eb7a772447f9f";
    }
  ];
}

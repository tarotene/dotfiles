---
name: Web の面のデザインシステム(Aero TUI)
description: 淡い水色のガラスの面に、等幅の端末風の表示を重ねる。外側はガラスのカード、内側は平坦なペイン。
colors:
  sky-ground: "#F5FAFD"
  sky-ground-deep: "#DCE3EE"
  sheet: "#FFFFFF"
  ink: "#171C1F"
  ink-soft: "#404750"
  outline: "#717881"
  outline-soft: "#C0C7D1"
  primary: "#005182"
  on-primary: "#FFFFFF"
  go-green: "#006C4C"
  caution-orange: "#773F00"
  fault-red: "#BA1A1A"
  fault-wash: "#FFDAD6"
  night-ground: "#0F1416"
  night-sheet: "#171C1F"
  night-ink: "#DEE3E6"
  night-primary: "#98CBFF"
typography:
  headline:
    fontFamily: "Space Grotesk, Noto Sans JP, sans-serif"
    fontSize: "28px"
    fontWeight: 600
    lineHeight: "34px"
    letterSpacing: "-0.5px"
  title:
    fontFamily: "Noto Sans JP, sans-serif"
    fontSize: "18px"
    fontWeight: 600
    lineHeight: "26px"
  body:
    fontFamily: "Noto Sans JP, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: "24px"
  label:
    fontFamily: "IBM Plex Mono, monospace"
    fontSize: "12px"
    fontWeight: 500
    letterSpacing: "0.25px"
  readout:
    fontFamily: "IBM Plex Mono, monospace"
    fontSize: "13px"
    fontWeight: 400
    fontFeature: "tnum"
rounded:
  sm: "4px"
  md: "8px"
  lg: "16px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  xxl: "32px"
components:
  glass-card:
    backgroundColor: "{colors.sheet}"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    padding: "16px"
  pane:
    backgroundColor: "{colors.sheet}"
    textColor: "{colors.ink}"
    rounded: "{rounded.md}"
  button-main:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-primary}"
    rounded: "{rounded.md}"
    padding: "0 16px"
    height: "44px"
  button-sub:
    backgroundColor: "{colors.sheet}"
    textColor: "{colors.primary}"
    rounded: "{rounded.md}"
    padding: "0 16px"
    height: "44px"
  key-chip:
    backgroundColor: "{colors.sheet}"
    textColor: "{colors.primary}"
    rounded: "{rounded.sm}"
    height: "24px"
---

# Design System: Web の面のデザインシステム(Aero TUI)

値の正本は Figma の file「Aero TUI — Core」 の変数であり、`../tokens/*.json` がその書き出し、`aero.tailwind.config.cjs`(Tailwind の設定)がそこからの生成物である(ADR-1916。手順は `../tokens/README.md`)。本文書はその読み方をまとめたものである。上記の値は、既定のテーマ(Daylight と、その対となる暗いテーマ Night)から主なものを抜粋した解説であり、相違がある場合は設定を正とする。実物は見本ページ `specimen.html` を参照のこと。

## 層とテーマ

Aero TUI は 1 つのシステムであり、3 つの層を持つ。名前と説明に用途の語を入れない(どの面がどのテーマを選ぶかは、面の台帳だけが持つ)。

| 層 | 中身 | 変えてよい人 |
|---|---|---|
| Core(中心) | 役割の名前の集合(`primary`・`on-primary`・`surface-container` など)、尺度の原始値(角丸・余白・書体)、動き、部品の見本 | 中心だけ |
| Theme(派生) | Core の役割に入れる値の組。役割の追加・削除はできない | テーマごと |
| Surface(面) | 構造・書体の使い分け・表現の濃淡。値は書かず、テーマを 1 つ選ぶ | 各リポジトリ |

テーマが変更してよい軸は、色、形(角丸の尺度)、密度(余白の尺度)、書体の声(書体と文字の段階)、表現(ガラスと端末風の濃さ)の 5 つである。動き(時間と緩急)は中心の値であり、テーマ側では変更しない。

| テーマ | 設定の接頭辞 | 継ぐ先 | 性格 | 条件 |
|---|---|---|---|---|
| Daylight | `daylight-`(色)。形・余白・書体・文字は接頭辞なし | —(既定) | 明るい氷色の地、すりガラスの面、等幅の読み出し | 明るい画面 |
| Night | `night-` | Daylight | Daylight の暗い対。平坦な面 | 暗い画面。影とぼかしを持たない |
| Abyss | `abyss-` | Night | 深い紺の地に、発光する空色とミント。変えるのは色と表現だけ | 暗い画面で、ガラスを濃く使う |
| Blueprint | `blueprint-` | Daylight | 角が硬く、青が濃い。欧文は Inter | 明るい画面 |
| Blueprint Night | `blueprint-night-` | Blueprint | Blueprint の暗い対 | 暗い画面 |
| Editorial | `editorial-` | Daylight | 色は Daylight と同じ。余白が広く、文字が大きい | 明るい画面。暗い対は持たない |

旧名との対応は次のとおり(2026-12-11 に改定)。

| 旧名 | 新名 |
|---|---|
| SORA Hub — … / Aero Terminal Modern Web(システムの呼び名) | Aero TUI |
| `light-*` | Daylight(`daylight-*`) |
| `dark-*` | Night(`night-*`) |
| PS2 深海ガラス / Aqua-Terminal OS(`ps2-*`) | Abyss(`abyss-*`) |
| Technical Blueprint(明・暗) | Blueprint・Blueprint Night |
| Executive Advisory Deck | Editorial |
| 接頭辞のない `accent`・`sky-glow`・`mint-glow` | テーマごとの役割(`daylight-accent` など) |

以下の節は、既定のテーマ(Daylight と Night)の読み方である。ほかのテーマは、同じ役割に別の値を入れたものであり、役割の意味と決まりは変わらない。

## Overview

**Creative North Star: 空の下の端末**

淡い水色の空を背景とし、その上にすりガラスのカードを浮かべる。カードの内部は端末画面のように平坦で、1px の罫線で区切り、数字と状態を等幅フォントで表示する。やわらかな外側と整然とした内側の対比が、本デザインの特徴である。

システムはこの 1 つである。面ごとに変更してよいのは、選ぶテーマ、構造(面の目的・利用場面・導線から決める)、書体(面の目的やデザインに合わせて選択可)、すりガラスや端末風の表現の濃淡である。操作のための面はそのまま使う。読み物の面は色やカードにとどめ、端末風の表現を薄くする。

**Key Characteristics:**
- 外側はガラス調カード(角丸 16px)、内側は平坦なペイン(角丸 8px、1px の罫線)。ガラス調要素は 1 画面につき 1〜2 枚にとどめる。
- 数字・時刻・件数・状態表示は等幅とし、桁位置を固定する。状態表示は角括弧で表記する(`[OK]`・`[!!]`・`[NG]`・`[>>]`)。
- キー案内は角括弧表記のラベル(`[a]`・`[j/k]`・`[Ctrl+Enter]`)、進捗状況はテキストによるインジケーター(`[###-----] 3/8`)とする。
- ダークモードおよび印刷時はカードも平坦にする(透過・ぼかし・影を適用しない)。

## Colors

色は、設定の語(`daylight-primary`・`night-surface-container-low` など。Material 3 の役割の名前にテーマの接頭辞を付けたもの)で指定する。16 進の値を面に直接書かない。

### Primary

空色の青(`primary`)。現在の件の枠、主操作、リンク、キーの札、選択行。

### Secondary / Tertiary

ミントの緑(`secondary`)と橙(`tertiary`)。装飾には使わず、状態の色としてのみ使う。

### Neutral

氷色の地(`background`・`surface-variant`)、白い面(`surface-container-lowest`)、墨の文字(`on-surface`)、薄い文字(`on-surface-variant`)、罫線(`outline-variant`・`outline`)。

### Status(意味を変えない)

緑(`secondary`)= 完了・成功、橙(`tertiary`)= 注意、赤(`error`)= エラー。色だけで伝えず、記号(`[OK]`・`[!!]`・`[NG]`)と文を添える。

### Named Rules

- **主色で塗った面の上の文字は `on-primary`。** 固定の白を指定しない(暗い画面では、淡い主色の上の白が読めない)。
- **薄い文字は `on-surface-variant` まで。** `outline` を文字の色にしない(小さい文字でコントラストが不足する)。

## Typography

既定のテーマの 3 書体(見出しは Space Grotesk、本文と題は Noto Sans JP、数字・ラベル・状態は IBM Plex Mono)は既定の候補であり、強制ではない(ADR-1888 D2)。面の目的やデザインに合わせて自由に書体を選べる。Google Fonts などのフォント CDN からの読み込みも、全 Web 面で許可する(ADR-1888 D1)。

### Hierarchy

display 40 / headline 28・22 / title 18・15 / body 15・14・12 / label 13・12・11 / mono 13・12(単位は px。設定の `fontSize`)。

### Named Rules

- **入力欄の文字は 16px 以上とする。** 小さいと、iOS が入力のたびに画面を拡大する。
- **補足の文字を 12px 未満にしない。**

## Layout

間隔は 4・8・12・16・24・32px(設定の `spacing`)とする。本文の 1 列は、閲覧画面で 40em 前後、操作画面で 56rem 前後とする。幅 390px で横スクロールを発生させない。

## Elevation & Depth

奥行きは 2 段階のみとする。背景の上のガラス調カード(淡い影と上端の白い 1px のハイライト)と、その中のフラットなペインで構成する。ペインには影を付けない。カードの中にカードを入れない。

### Named Rules

- **ガラス調の表現は外側にのみ使う。** 内側の表・一覧・コードは、フラットなペインに配置する。
- **画像が主役の画面ではガラス調の表現を使わない。** 画像の配色を損なうためである。

## Shapes

角丸は、バッジが 4px、ペインとボタンが 8px、カードが 16px とする。角を完全に丸めたバッジ(`full`)は、状態を示す小さな表示にのみ使う。

## Components

見本ページ `specimen.html` とその入力ファイル `specimen.input.css` が、組み合わせの見本を保持する。各画面では、必要な組み合わせを自身の CSS に命名して定義する(画面間で共有しない)。

### Buttons

等幅のラベル、8px の角丸、1px の罫、高さ 44px。主操作だけを主色で塗り、1 画面に 1 つにする。

### Choices

キーの札付きの行。選んだ行は主色で塗る。キーで選べるものは、同じ操作を押せる行としても置く。

### Status / Alerts / Empty / Table

状態は等幅で項目の横に出す。知らせは罫の色と文で伝える。空の状態は破線の枠に、次に何をすればよいかを 1 文で書く。表はペインの中に置き、見出しの行を等幅のラベルにする。

## Do's and Don'ts

### Do:

- 外側をやわらかく、内側をきっちり。
- 数字と状態を、等幅でそろえる。
- 暗い画面と印刷で、平坦にする。

### Don't:

- ガラスのカードを重ねない。画面を埋めない。
- 状態の色(緑・橙・赤)を、飾りに使わない。
- 第三者の配信元から、スクリプト・非フォント外部スタイル・画像を読み込まない(フォント CDN からの書体読み込みは許可)。

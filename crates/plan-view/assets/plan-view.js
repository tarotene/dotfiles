/*
 * plan-view のページ内の振る舞い(印刷・コピー)。設計と根拠: docs/agents/plan-view.md
 *
 * - 依存なし。外部の URL を持たない。HTML を文字列で組み立てず、スタイルを属性で書かない
 *   (config/web/behavior.js と同じ流儀。出し入れは `hidden` 属性とクラスで行う。plan-view の
 *   テストが、禁じた書き方の不在を検査する)。
 * - プランの Markdown は、`<script type="application/json" id="plan-source">` に文字列として入っている
 *   (plan-view が `<` を `<` にして埋める)。ここから、全文のコピーと、節ごとのコピーを作る。
 * - JS が動かなくても、本文は読める(ボタンが効かないだけ)。
 */
(function () {
  "use strict";

  /** 要素を作る。文字は `textContent` で入れる。 */
  function make(tag, className, text) {
    var e = document.createElement(tag);
    if (className) e.className = className;
    if (text !== undefined) e.textContent = text;
    return e;
  }

  function ready(fn) {
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", fn);
    else fn();
  }

  /** 埋め込まれたプランの Markdown。読めなければ null。 */
  function planSource() {
    var e = document.getElementById("plan-source");
    if (!e) return null;
    try {
      var v = JSON.parse(e.textContent);
      return typeof v === "string" ? v : null;
    } catch (_) {
      return null;
    }
  }

  /** クリップボードへ書く。`navigator.clipboard` がなければ textarea 経由で書く。 */
  function copyText(text) {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard.writeText(text);
    }
    return new Promise(function (resolve, reject) {
      var t = make("textarea", "copy-buffer");
      t.value = text;
      t.setAttribute("readonly", "");
      document.body.appendChild(t);
      t.select();
      var ok = false;
      try {
        ok = document.execCommand("copy");
      } catch (_) {
        ok = false;
      }
      document.body.removeChild(t);
      if (ok) resolve();
      else reject(new Error("copy failed"));
    });
  }

  /** 結果の表示(`.status`)。数秒で消す。 */
  function notifier(status) {
    var timer = null;
    return function (text, state) {
      if (!status) return;
      status.textContent = text;
      status.setAttribute("data-state", state);
      status.hidden = false;
      if (timer) clearTimeout(timer);
      timer = setTimeout(function () {
        status.hidden = true;
      }, 3000);
    };
  }

  function copyWithNotice(text, notify, what) {
    copyText(text).then(
      function () {
        notify(what + "をコピーしました", "saved");
      },
      function () {
        notify("コピーできませんでした", "failed");
      }
    );
  }

  /** 印刷。`mode` が "checklist" なら、検証のチェックリストだけを刷る(CSS が `data-print` を見る)。 */
  function printAs(mode) {
    var root = document.documentElement;
    if (mode) root.setAttribute("data-print", mode);
    function done() {
      root.removeAttribute("data-print");
      window.removeEventListener("afterprint", done);
    }
    window.addEventListener("afterprint", done);
    window.print();
  }

  /**
   * `## ` の節に分ける(フェンスの内側の `##` は見出しにしない)。
   * 戻り値: [{ lines: [...] }]。最初の `## ` より前(題名・メタ行)は含めない。
   */
  function h2Sections(src) {
    var out = [];
    var cur = null;
    var fence = false;
    src.split("\n").forEach(function (line) {
      var isFence = /^\s*(```|~~~)/.test(line);
      if (!fence && !isFence && /^##\s/.test(line)) {
        cur = { lines: [] };
        out.push(cur);
      }
      if (cur) cur.lines.push(line);
      if (isFence) fence = !fence;
    });
    return out;
  }

  /** 見出しの直後に「この節をコピー」を足す。節の数が DOM と合わないときは、何も足さない(取り違えを避ける)。 */
  function addSectionCopy(src, notify) {
    var sections = h2Sections(src);
    var heads = Array.prototype.slice.call(document.querySelectorAll("h2"));
    if (sections.length === 0 || sections.length !== heads.length) return;
    heads.forEach(function (h, i) {
      var text = sections[i].lines.join("\n").replace(/\s+$/, "") + "\n";
      var wrap = make("div", "section-tools");
      var b = make("button", "btn-link", "この節をコピー");
      b.type = "button";
      b.addEventListener("click", function () {
        copyWithNotice(text, notify, "節の Markdown");
      });
      wrap.appendChild(b);
      h.insertAdjacentElement("afterend", wrap);
    });
  }

  /** コードブロックごとに、ブロックの上の行へ、右寄せでコピーのボタンを足す(文字に重ねない)。 */
  function addCodeCopy(notify) {
    Array.prototype.forEach.call(document.querySelectorAll("pre"), function (pre) {
      var parent = pre.parentElement;
      var host = parent && parent.classList.contains("sourceCode") ? parent : null;
      if (!host) {
        host = make("div", "code-host");
        pre.parentNode.insertBefore(host, pre);
        host.appendChild(pre);
      }
      var b = make("button", "btn-link copy-code", "コピー");
      b.type = "button";
      b.addEventListener("click", function () {
        copyWithNotice(pre.textContent, notify, "コードブロック");
      });
      host.insertBefore(b, host.firstChild);
    });
  }

  ready(function () {
    var tools = document.querySelector(".plan-tools");
    var notify = notifier(tools ? tools.querySelector(".status") : null);
    var src = planSource();

    if (tools) {
      tools.addEventListener("click", function (ev) {
        var t = ev.target;
        var act = t && t.getAttribute ? t.getAttribute("data-act") : null;
        if (act === "print") printAs(null);
        else if (act === "print-checklist") printAs("checklist");
        else if (act === "copy-plan" && src !== null) copyWithNotice(src, notify, "プランの Markdown");
      });
    }
    if (src !== null) addSectionCopy(src, notify);
    addCodeCopy(notify);
  });
})();

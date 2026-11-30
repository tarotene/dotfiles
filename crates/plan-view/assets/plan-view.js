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
      // 差分の表示(`+`・`-` つきの行)は、コードではないので、コピーのボタンを付けない。
      if (pre.classList.contains("plan-diff-lines")) return;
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

  /** 本文の `h2`。ページ内の JS が足す要素と、plan-view が生成する HTML は、見出しを使わない。 */
  function headings() {
    return Array.prototype.slice.call(document.querySelectorAll("h2"));
  }

  /**
   * 目次(広い画面だけ、CSS が出す)。現在の節は `aria-current="location"` で示す。画面の上の 3 分の 1 に
   * 入った最初の `h2` を、現在とする。入っている `h2` がないとき(節の途中)は、直前のままにする。
   */
  function addToc(heads) {
    if (heads.length < 3) return;
    var nav = make("nav", "plan-toc");
    nav.setAttribute("aria-label", "目次");
    nav.appendChild(make("p", "plan-block-title", "目次"));
    var ol = make("ol");
    var links = {};
    heads.forEach(function (h) {
      if (!h.id) return;
      var li = make("li");
      var a = make("a", "", h.textContent);
      a.href = "#" + h.id;
      li.appendChild(a);
      ol.appendChild(li);
      links[h.id] = a;
    });
    nav.appendChild(ol);
    document.body.appendChild(nav);
    if (!("IntersectionObserver" in window)) return;
    var current = null;
    var visible = {};
    function mark(id) {
      if (current === id) return;
      if (current && links[current]) links[current].removeAttribute("aria-current");
      current = id;
      if (links[id]) links[id].setAttribute("aria-current", "location");
    }
    var io = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (e) {
          visible[e.target.id] = e.isIntersecting;
        });
        for (var i = 0; i < heads.length; i++) {
          if (visible[heads[i].id]) {
            mark(heads[i].id);
            return;
          }
        }
      },
      { rootMargin: "0px 0px -65% 0px" }
    );
    heads.forEach(function (h) {
      if (h.id) io.observe(h);
    });
  }

  function two(n) {
    return n < 10 ? "0" + n : String(n);
  }

  /** 見出しの文を、突き合わせ用に整える(Rust の `diff::norm_title` と同じ規則: 飾りと空白を落とす)。 */
  function normTitle(s) {
    return s.replace(/[`*\s]/g, "");
  }

  /**
   * 前の版との差分。比べる版の選択(`#plan-diff-select`)で、差分のブロックを切り替え、見出しに「追加」「変更」の印を付ける。
   * 版の保存時刻は、端末のタイムゾーンの時刻にして、選択肢に添える(Rust は時刻の書式を持たない)。
   */
  function addDiff(heads) {
    var sel = document.getElementById("plan-diff-select");
    var marksEl = document.getElementById("plan-diff-marks");
    if (!sel || !marksEl) return;
    var marks;
    try {
      marks = JSON.parse(marksEl.textContent);
    } catch (_) {
      return;
    }
    Array.prototype.forEach.call(sel.options, function (o) {
      var saved = Number(o.getAttribute("data-saved"));
      if (saved > 0) {
        var d = new Date(saved * 1000);
        o.textContent = "v" + o.value + "(" + two(d.getHours()) + ":" + two(d.getMinutes()) + ")";
      }
    });
    function apply() {
      var from = Number(sel.value);
      Array.prototype.forEach.call(document.querySelectorAll(".plan-diff-body"), function (b) {
        b.hidden = Number(b.getAttribute("data-from")) !== from;
      });
      Array.prototype.forEach.call(document.querySelectorAll(".plan-changed"), function (e) {
        e.parentNode.removeChild(e);
      });
      var m = marks.filter(function (x) {
        return x.from === from;
      })[0];
      if (!m) return;
      heads.forEach(function (h) {
        var t = normTitle(h.textContent);
        var kind = m.added.indexOf(t) >= 0 ? "追加" : m.changed.indexOf(t) >= 0 ? "変更" : null;
        if (kind) h.appendChild(make("span", "plan-badge plan-changed", kind + "(v" + from + " から)"));
      });
    }
    sel.addEventListener("change", apply);
    apply();
  }

  /** j / k(と ] / [)で、次・前の節の見出しへ。共有部品の `keyguard` を使う(ボタンの Enter・Space などを奪わない)。 */
  function addKeys(heads) {
    if (!window.pageBehavior || heads.length === 0) return;
    function jump(dir) {
      var target = null;
      var i;
      if (dir > 0) {
        for (i = 0; i < heads.length; i++) {
          if (heads[i].getBoundingClientRect().top > 8) {
            target = heads[i];
            break;
          }
        }
      } else {
        for (i = heads.length - 1; i >= 0; i--) {
          if (heads[i].getBoundingClientRect().top < -8) {
            target = heads[i];
            break;
          }
        }
      }
      if (target) target.scrollIntoView({ block: "start" });
      else if (dir < 0) window.scrollTo(0, 0);
    }
    var next = function () {
      jump(1);
    };
    var prev = function () {
      jump(-1);
    };
    window.pageBehavior.keyguard({ j: next, "]": next, k: prev, "[": prev });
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
    var heads = headings();
    // 目次は、見出しに印が付く前の文字で作る(印の文字が目次に入らない)。
    addToc(heads);
    addDiff(heads);
    addKeys(heads);
  });
})();

/*
 * plan-view のページ内の振る舞い(印刷・コピー)。設計と根拠: docs/agents/plan-view.md
 *
 * - 依存なし。外部の URL を持たない。HTML を文字列で組み立てず、スタイルを属性で書かない
 *   (vendor/design/web/behavior.js と同じ流儀。出し入れは `hidden` 属性とクラスで行う。plan-view の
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

  // ── フィードバックの文の組み立て(段5。コピーするだけで、送信はしない) ─────────────────

  /** localStorage は、読めない・書けない環境がある(プライベートウィンドウなど)。失敗は黙って飲み、画面は保存なしで動く。 */
  function storageGet(key) {
    try {
      return window.localStorage.getItem(key);
    } catch (_) {
      return null;
    }
  }
  function storageSet(key, value) {
    try {
      window.localStorage.setItem(key, value);
    } catch (_) {
      /* 保存できなくても、入力は画面に残る */
    }
  }
  function storageDel(key) {
    try {
      window.localStorage.removeItem(key);
    } catch (_) {
      /* 同上 */
    }
  }

  function clip(s, n) {
    return s.length > n ? s.slice(0, n) + "…" : s;
  }

  /** `D12` の数の順に並べる。 */
  function byDn(a, b) {
    return Number(a.slice(1)) - Number(b.slice(1));
  }

  /** 本文の見本(`### S1: …`)の見出しへ移る。ID は `S` と数字だけを受ける(正規表現に入れるため)。 */
  function gotoSample(id) {
    if (!/^S\d+$/.test(id)) return;
    var re = new RegExp("^" + id + "(?![0-9A-Za-z])");
    var hs = document.querySelectorAll("h3, h4");
    for (var i = 0; i < hs.length; i++) {
      if (re.test((hs[i].textContent || "").trim())) {
        hs[i].scrollIntoView({ block: "start" });
        return;
      }
    }
  }

  /**
   * 見本の状態の言い方。採用する候補(`採用 A`・`どれも採らない`)と、裁定(OK・NG・保留)を `・` でつなぐ。
   * 候補を選んだうえでの OK は、`採用 A` だけにする(同じことを 2 度言わない)。何もなければ ""。
   */
  function sampleStatus(s) {
    var parts = [];
    if (s.pick === "none") parts.push("どれも採らない");
    else if (s.pick) parts.push("採用 " + s.pick.slice(s.pick.lastIndexOf("-") + 1));
    if (s.v && !(s.v === "OK" && parts.length)) parts.push(s.v);
    return parts.join("・");
  }

  /**
   * 見本が決まっているか。候補があれば、候補を選び(裁定は OK か未選択)、候補がなければ OK。
   * NG・保留・どれも採らないは、決まっていない(直して出し直す)。
   */
  function sampleResolved(s) {
    if (s.hasPick) return !!s.pick && s.pick !== "none" && (!s.v || s.v === "OK");
    return s.v === "OK";
  }

  /**
   * 設計判断の裁定(OK・NG・保留)と、見本の裁定、文へのメモ、全体のメモから、端末に貼る文を作る。何も入力がなければ ""。
   * 状態は `{ dn: { D1: {v, memo} }, samples: { S1: {pick, v, memo, hasPick} }, notes: [{quote, memo}], overall }`。
   */
  function buildFeedback(st, title) {
    var oks = [];
    var rest = [];
    Object.keys(st.dn)
      .sort(byDn)
      .forEach(function (id) {
        var d = st.dn[id];
        if (d.v === "OK" && !d.memo) oks.push(id);
        else if (d.v || d.memo) rest.push("- " + id + ": " + (d.v || "(未選択)") + (d.memo ? " — " + d.memo : ""));
      });
    var sampleOks = [];
    var sampleRest = [];
    Object.keys(st.samples || {})
      .sort(byDn)
      .forEach(function (id) {
        var s = st.samples[id];
        var status = sampleStatus(s);
        if (status === "OK" && !s.memo) sampleOks.push(id);
        else if (status || s.memo) sampleRest.push("- " + id + ": " + (status || "(未選択)") + (s.memo ? " — " + s.memo : ""));
      });
    var notes = st.notes.filter(function (n) {
      return n.memo;
    });
    var out = [];
    if (oks.length || rest.length) {
      out.push("設計判断");
      if (oks.length) out.push("- OK: " + oks.join("・"));
      out = out.concat(rest);
    }
    if (sampleOks.length || sampleRest.length) {
      if (out.length) out.push("");
      out.push("見本");
      if (sampleOks.length) out.push("- OK: " + sampleOks.join("・"));
      out = out.concat(sampleRest);
    }
    if (notes.length) {
      if (out.length) out.push("");
      out.push("文へのメモ");
      notes.forEach(function (n) {
        out.push("- 「" + clip(n.quote, 80) + "」 — " + n.memo);
      });
    }
    if (st.overall) {
      if (out.length) out.push("");
      out.push("全体");
      out.push(st.overall);
    }
    if (!out.length) return "";
    return "プランへのフィードバック: " + title + "\n\n" + out.join("\n") + "\n";
  }

  function addReview() {
    var panel = document.querySelector(".plan-review");
    if (!panel) return;
    var list = panel.querySelector(".plan-notes");
    var overall = panel.querySelector(".plan-review-overall-text");
    var preview = panel.querySelector(".plan-review-preview");
    var noteBtn = document.querySelector('.pv-tools [data-act="note"]');
    var panelNotify = notifier(panel.querySelector(".status"));
    var key = "plan-view-review:" + window.location.pathname;
    var lastSel = "";

    function addNote(quote, memo) {
      var li = make("li", "plan-note");
      li.setAttribute("data-quote", quote);
      li.appendChild(make("blockquote", "plan-note-quote", clip(quote, 160)));
      var input = make("input", "plan-note-memo");
      input.type = "text";
      input.placeholder = "この文へのメモ";
      input.setAttribute("aria-label", "この文へのメモ");
      input.autocomplete = "off";
      input.value = memo || "";
      var del = make("button", "btn-link", "消す");
      del.type = "button";
      del.addEventListener("click", function () {
        list.removeChild(li);
        save();
      });
      li.appendChild(input);
      li.appendChild(del);
      list.appendChild(li);
      return input;
    }

    function collect() {
      var dn = {};
      Array.prototype.forEach.call(document.querySelectorAll(".plan-card-review"), function (fs) {
        var checked = fs.querySelector("input[type=radio]:checked");
        var memo = fs.querySelector(".plan-card-memo");
        dn[fs.getAttribute("data-dn")] = {
          v: checked ? checked.value : "",
          memo: memo ? memo.value.trim() : "",
        };
      });
      var samples = {};
      Array.prototype.forEach.call(document.querySelectorAll(".plan-sample-review"), function (fs) {
        var pick = fs.querySelector('input[data-role="pick"]:checked');
        var verdict = fs.querySelector('input[data-role="verdict"]:checked');
        var memo = fs.querySelector(".plan-card-memo");
        samples[fs.getAttribute("data-sample")] = {
          pick: pick ? pick.value : "",
          v: verdict ? verdict.value : "",
          memo: memo ? memo.value.trim() : "",
          hasPick: !!fs.querySelector('input[data-role="pick"]'),
        };
      });
      var notes = Array.prototype.map.call(list.querySelectorAll(".plan-note"), function (li) {
        return { quote: li.getAttribute("data-quote") || "", memo: li.querySelector(".plan-note-memo").value.trim() };
      });
      return { dn: dn, samples: samples, notes: notes, overall: overall.value.trim() };
    }

    function save() {
      storageSet(key, JSON.stringify(collect()));
    }

    function restore() {
      var raw = storageGet(key);
      if (!raw) return;
      var st;
      try {
        st = JSON.parse(raw);
      } catch (_) {
        return;
      }
      if (!st || typeof st !== "object") return;
      Object.keys(st.dn || {}).forEach(function (id) {
        // 保存した値は信用しない(`D` と数字だけ。セレクタに入れるため)。
        if (!/^D\d+$/.test(id)) return;
        var fs = document.querySelector('.plan-card-review[data-dn="' + id + '"]');
        if (!fs) return;
        var d = st.dn[id] || {};
        Array.prototype.forEach.call(fs.querySelectorAll("input[type=radio]"), function (r) {
          r.checked = r.value === d.v;
        });
        var memo = fs.querySelector(".plan-card-memo");
        if (memo && typeof d.memo === "string") memo.value = d.memo;
      });
      Object.keys(st.samples || {}).forEach(function (id) {
        // 保存した値は信用しない(`S` と数字だけ。セレクタに入れるため)。選択は、ラジオの値との一致で戻す(値はセレクタに入れない)。
        if (!/^S\d+$/.test(id)) return;
        var fs = document.querySelector('.plan-sample-review[data-sample="' + id + '"]');
        if (!fs) return;
        var s = st.samples[id] || {};
        Array.prototype.forEach.call(fs.querySelectorAll('input[data-role="pick"]'), function (r) {
          r.checked = r.value === s.pick;
        });
        Array.prototype.forEach.call(fs.querySelectorAll('input[data-role="verdict"]'), function (r) {
          r.checked = r.value === s.v;
        });
        var memo = fs.querySelector(".plan-card-memo");
        if (memo && typeof s.memo === "string") memo.value = s.memo;
      });
      (Array.isArray(st.notes) ? st.notes : []).forEach(function (n) {
        if (n && typeof n.quote === "string" && n.quote) addNote(n.quote, typeof n.memo === "string" ? n.memo : "");
      });
      if (typeof st.overall === "string") overall.value = st.overall;
      if (list.children.length || st.overall) panel.open = true;
    }

    function clear() {
      Array.prototype.forEach.call(document.querySelectorAll(".plan-card-review"), function (fs) {
        Array.prototype.forEach.call(fs.querySelectorAll("input[type=radio]"), function (r) {
          r.checked = false;
        });
        var memo = fs.querySelector(".plan-card-memo");
        if (memo) memo.value = "";
      });
      Array.prototype.forEach.call(document.querySelectorAll(".plan-sample-review"), function (fs) {
        Array.prototype.forEach.call(fs.querySelectorAll("input[type=radio]"), function (r) {
          r.checked = false;
        });
        var memo = fs.querySelector(".plan-card-memo");
        if (memo) memo.value = "";
      });
      while (list.firstChild) list.removeChild(list.firstChild);
      overall.value = "";
      preview.value = "";
      preview.hidden = true;
      storageDel(key);
    }

    function openPanel() {
      panel.open = true;
      panel.scrollIntoView({ block: "start" });
    }

    // 選んだ文を覚える。ボタンを押すと選択が消える環境があるので、直前の選択を持っておく。
    document.addEventListener("selectionchange", function () {
      var sel = window.getSelection();
      if (!sel || sel.rangeCount === 0) return;
      var text = String(sel).replace(/\s+/g, " ").trim();
      if (!text) return;
      var n = sel.anchorNode;
      var el = n && (n.nodeType === 1 ? n : n.parentElement);
      if (el && el.closest && el.closest(".plan-review, .pv-tools, .pv-toc, .plan-card-review, .plan-sample-review")) return;
      lastSel = text;
      if (noteBtn) noteBtn.disabled = false;
    });

    document.addEventListener("click", function (ev) {
      var t = ev.target;
      var act = t && t.getAttribute ? t.getAttribute("data-act") : null;
      if (act === "note" && lastSel) {
        panel.open = true;
        var input = addNote(lastSel, "");
        lastSel = "";
        if (noteBtn) noteBtn.disabled = true;
        window.getSelection().removeAllRanges();
        save();
        panel.scrollIntoView({ block: "start" });
        input.focus();
      } else if (act === "review") {
        openPanel();
      } else if (act === "goto-sample") {
        gotoSample(t.getAttribute("data-sample") || "");
      } else if (act === "clear-review") {
        clear();
        panelNotify("入力を消しました", "saved");
      } else if (act === "build-feedback") {
        var text = buildFeedback(collect(), document.title || "プラン");
        if (!text) {
          panelNotify("入力がありません(設計判断・見本の裁定・文へのメモ・全体のメモのどれかを書いてください)", "failed");
          return;
        }
        preview.value = text;
        preview.hidden = false;
        copyWithNotice(text, panelNotify, "フィードバックの文");
      }
    });

    // 入力のたびに保存する(閉じてしまっても、同じページを開き直せば戻る)。
    document.addEventListener("input", function (ev) {
      var t = ev.target;
      if (t && t.closest && t.closest(".plan-card-review, .plan-sample-review, .plan-review")) save();
    });
    document.addEventListener("change", function (ev) {
      var t = ev.target;
      if (t && t.closest && t.closest(".plan-card-review, .plan-sample-review")) save();
    });

    restore();
    return {
      /** いまの入力から組み立てた、フィードバックの文(入力がなければ "")。承認のボタン(差し戻し)が使う。 */
      feedback: function () {
        return buildFeedback(collect(), document.title || "プラン");
      },
      open: openPanel,
      /** まだ決まっていない見本の ID(数の順)。承認の枠が、「見本の選択は承認では届かない」と出すのに使う。 */
      pendingSamples: function () {
        var s = collect().samples;
        return Object.keys(s)
          .sort(byDn)
          .filter(function (id) {
            return !sampleResolved(s[id]);
          });
      },
      /** 保存していた入力を消す。新しい版のプランに、前の版への裁定を引き継がないため(同じページのパスなので、残ってしまう)。 */
      forget: function () {
        storageDel(key);
      },
    };
  }

  // ── 承認・差し戻し(段6。手元の待受けから配られたページだけで働く) ─────────────────

  // 承認・差し戻しの操作(モードの選択とボタン)は、`awaiting`(gate を全部通って、hook が待っている)のときだけ出る。
  // それ以外は、状態の 1 行だけを出す。`checking` は、検査中のこともあれば、gate に差し戻されて Claude が直している最中のこともある
  // (この画面からは見分けられない)ので、どちらでも本当のことだけを言う(deny のあとは、端末にも承認の確認は出ていない)。
  var APPROVAL_TEXT = {
    checking: "検査中です。通ると、ここで承認・差し戻しできます。差し戻された場合は、直した版でこの画面が更新されます。",
    awaiting: "検査を通りました。画面の下の操作で、承認・差し戻しできます(端末でも決められます)。",
    delivering: "決定を Claude Code に渡しています…",
    terminal: "端末で決まりました。次の版は、新しい窓で開きます(閉じて構いません)。",
    undelivered: "決定が Claude Code に渡りませんでした(端末で先に決まりました)。端末を確かめてください。",
    clearFailed: "端末のダイアログで、コンテキストをクリアする選択肢を押せませんでした。端末で選んでください。",
    superseded: "この待受けは終わりました。新しい版は、新しい窓で開きます。",
  };

  /**
   * 承認・差し戻しのボタン。`http:` で配られたとき(承認の待受けがあるとき)だけ出す。`file:` で開いたページには出ない。
   * 状態は、待受けの `/state` を 1 秒ごとに読む。`awaiting`(hook が待っている)の間だけ、ボタンが押せる。
   * 決定は `/decide` に送る。待受けは、決定を hook に渡し、hook が Claude Code に返す。端末で先に決めると、状態が `terminal` になる。
   */
  function addApproval(review) {
    var box = document.querySelector(".pv-decision");
    if (!box || window.location.protocol !== "http:") return;
    var base = window.location.pathname.replace(/[^/]*$/, "");
    var stateEl = box.querySelector(".pv-decision-state");
    var samplesNote = box.querySelector(".pv-decision-samples");
    var actions = box.querySelector(".pv-actions");
    var approve = box.querySelector('[data-act="approve"]');
    var reject = box.querySelector('[data-act="reject"]');
    // 「コンテキストをクリアして進める」。hook が端末のダイアログにその選択肢を見つけたとき(`/state` の `clearOption`)だけ出す。
    var clearRow = box.querySelector(".plan-approval-clear");
    var clearLabel = box.querySelector(".plan-approval-clear-label");
    var failures = 0;
    var current = "";
    var timer = null;
    // この窓から決定を送ったか(`terminal` になったとき、「渡らなかった」と「端末で決まった」を言い分ける)。
    var sent = false;
    // 渡ったと分かって、窓を閉じる手順に入ったか(二重に閉じない)。
    var closing = false;
    // 版の更新による再読み込み(`pagehide` で `bye` を送らない。窓が閉じたのではない)。
    var reloading = false;
    // このページが表示している版。待受けが、配るときに `<meta name="plan-view-version">` として差し込む。
    var meta = document.querySelector('meta[name="plan-view-version"]');
    var myVersion = meta ? Number(meta.getAttribute("content")) : 0;
    box.hidden = false;

    function isFinal(p) {
      return p === "decided" || p === "terminal" || p === "superseded";
    }
    // 決まっていない見本があるまま承認できる間は、「見本の選択・NG・メモは承認では届かない」と、常に出す(止めはしない。確認の
    // ダイアログも使わない)。承認は文を運ばないので、見本への返事は、差し戻しで返す。
    function updateSamplesNote() {
      if (!samplesNote) return;
      var pending = review ? review.pendingSamples() : [];
      var on = current === "awaiting" && pending.length > 0;
      samplesNote.hidden = !on;
      samplesNote.textContent = on
        ? "見本 " +
          pending.length +
          " 件(" +
          pending.join("・") +
          ")が、まだ決まっていません。選んだ候補・NG・保留・メモは、承認では届きません(このまま承認すると、見本は書かれたとおりで進みます)。直してほしいときは、差し戻して返してください。"
        : "";
    }
    // 操作(モードの選択とボタン)は、承認できる(`awaiting`)ときだけ出す。押せない操作を、無効にして並べない。
    function show(phase, text) {
      current = phase;
      box.setAttribute("data-phase", phase);
      stateEl.textContent = text || APPROVAL_TEXT[phase] || "";
      updateSamplesNote();
      var on = phase === "awaiting";
      actions.hidden = !on;
      approve.disabled = !on;
      reject.disabled = !on;
      // 画面の下の帯が、本文の末尾に重ならないよう、余白を足す(CSS が、この属性を見る)。
      document.documentElement.setAttribute("data-pv-actions", on ? "on" : "off");
    }
    function pollSoon() {
      if (timer) clearTimeout(timer);
      timer = setTimeout(poll, 0);
    }
    // 端末のダイアログに clear context の選択肢があるときだけ、その選択を出す。なくなったら(版が替わったなど)、隠して、
    // 選ばれていれば既定(確認しながら進める)に戻す。
    function updateClearOption(label) {
      if (!clearRow) return;
      var on = typeof label === "string" && label !== "";
      clearRow.hidden = !on;
      if (clearLabel) clearLabel.textContent = on ? "(端末の「" + label + "」を押します。モードは端末の文言のとおり)" : "";
      var input = clearRow.querySelector("input");
      if (!on && input && input.checked) {
        input.checked = false;
        var def = box.querySelector('input[name=approval-mode][value="default"]');
        if (def) def.checked = true;
      }
    }
    var CLOSE_TEXT = {
      reject: "差し戻しました。この窓を閉じます。新しい版は、新しい窓で開きます。",
      "clear-context": "端末でコンテキストをクリアして承認しました。この窓を閉じます。",
      terminal: "端末で決まりました。この窓を閉じます。差し戻した場合、直した版は新しい窓で開きます。",
    };
    // 決定が hook に渡ったあと、または端末で決まったあと、窓を閉じる。閉じられない環境(スクリプトが開いた窓でない、など)では、案内に替える。
    function closeAfterDelivery(action) {
      if (closing) return;
      closing = true;
      show(
        action === "terminal" ? "terminal" : "decided",
        CLOSE_TEXT[action] || "承認しました。この窓を閉じます。端末に戻ってください。"
      );
      setTimeout(function () {
        // 閉じる前に、`bye` を待受けに届ける(閉じる窓がブラウザの最後の窓だと、ブラウザが終わって、`pagehide` の合図が
        // 失われることがある。実測。届かないと、待受けは、閉じた窓を最大 75 秒「開いている」とみなし、直した版の窓が開かない)。
        // 閉じられなかったときは、次の読み取りで、また「開いている」に戻る。
        var closeNow = function () {
          try {
            window.close();
          } catch (_) {
            /* 閉じられなければ、下の案内に進む */
          }
          // 閉じられていれば、このタイマーは動かない(ページが消える)。動いたなら、窓は残っている。閉じかけの窓は、もう更新を
          // 読まない(待受けは、次の版を新しい窓で開く)。
          setTimeout(function () {
            stateEl.textContent =
              "この窓は自動で閉じられませんでした。Ctrl+W で閉じてください(新しい版は、新しい窓で開きます)。";
          }, 500);
        };
        try {
          fetch(base + "bye", { method: "POST", keepalive: true }).then(closeNow, closeNow);
        } catch (_) {
          closeNow();
        }
      }, 700);
    }
    function poll() {
      // 閉じる手順に入った窓は、もう読まない(待受けは、次の版を新しい窓で開く。閉じかけの窓が版の更新で読み込み直すと、窓が 2 つになる)。
      if (closing) return;
      fetch(base + "state", { cache: "no-store" })
        .then(function (r) {
          return r.json();
        })
        .then(function (v) {
          if (closing) return;
          failures = 0;
          // 新しい版が出た(同じ窓で、新しい版を見せる)。前の版への裁定・メモは、新しい版に引き継がない。
          if (myVersion && typeof v.version === "number" && v.version !== myVersion) {
            if (review) review.forget();
            reloading = true;
            window.location.reload();
            return;
          }
          updateClearOption(v.phase === "awaiting" ? v.clearOption : null);
          if (v.phase === "decided") {
            // 押された(`decided`)だけでは、Claude Code に渡ったとは限らない。渡った(`delivered`)と分かってから閉じる。
            if (v.delivered) closeAfterDelivery(v.action);
            else if (current !== "decided") show("decided", APPROVAL_TEXT.delivering);
          } else if (v.phase === "terminal" && v.reason === "clear-failed") {
            // clear context を端末で押せなかった。窓は閉じずに、端末で選ぶよう出す。
            if (current !== "terminal") show("terminal", APPROVAL_TEXT.clearFailed);
          } else if (v.phase === "terminal" && (current === "awaiting" || current === "decided")) {
            // 承認を待っている間(またはブラウザで押した決定の受け渡し待ち)に、端末で決まった。ブラウザで決めたときと同じく、窓を閉じる。
            // 最初から `terminal` のページ(開き直した窓)は、閉じない。
            closeAfterDelivery("terminal");
          } else if (v.phase !== current) {
            show(v.phase, v.phase === "terminal" && sent ? APPROVAL_TEXT.undelivered : null);
          }
          // 渡るのを待つ間は、短い間隔で読む。決まったあとも、読み続ける(新しい版が出たら、この窓を更新するため)。
          var wait = v.phase === "decided" && !v.delivered ? 300 : isFinal(v.phase) ? 3000 : 1000;
          timer = setTimeout(poll, wait);
        })
        .catch(function () {
          // 決まったあとに待受けがいなくなった(窓を開いたまま、時間が過ぎた)ときは、最後の表示のまま、静かに止める。
          if (isFinal(current)) return;
          failures += 1;
          if (failures >= 3) show("gone", "待受けとの接続が切れました。端末で決めてください。");
          else timer = setTimeout(poll, 1000);
        });
    }
    function send(body) {
      approve.disabled = true;
      reject.disabled = true;
      fetch(base + "decide", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        // 表示している版を付ける。待受けは、いまの版と違う要求を受けない(旧版のページから送った承認が、新版の承認にならない)。
        body: JSON.stringify(Object.assign({ version: myVersion }, body)),
      })
        .then(function (r) {
          return r.json().then(function (v) {
            return { ok: r.ok, v: v };
          });
        })
        .then(function (res) {
          if (res.ok) {
            // 待受けが受けた。hook に渡るのを待って(すぐ読む)、渡ったら窓を閉じる。
            sent = true;
            show("decided", APPROVAL_TEXT.delivering);
            pollSoon();
          } else {
            stateEl.textContent = (res.v && res.v.error) || "送れませんでした。";
            if (current === "awaiting") {
              approve.disabled = false;
              reject.disabled = false;
            }
          }
        })
        .catch(function () {
          stateEl.textContent = "送れませんでした(待受けに届きません)。端末で決めてください。";
        });
    }

    approve.addEventListener("click", function () {
      var m = box.querySelector("input[name=approval-mode]:checked");
      // 承認は、必ずモードを持つ(待受けも、モードのない承認を受けない)。選びが読めないときは、黙って別のモードに
      // 倒さず、送らない。
      if (!m || !m.value) {
        stateEl.textContent = "承認したあとのモードを選んでください。";
        return;
      }
      if (m.value === "clear-context") send({ action: "clear-context" });
      else send({ action: "approve", mode: m.value });
    });
    reject.addEventListener("click", function () {
      var text = review ? review.feedback() : "";
      if (!text) {
        stateEl.textContent =
          "差し戻すには、先に「フィードバックの文」の枠に、設計判断・見本の裁定かメモを書いてください(枠を開きました)。";
        if (review) review.open();
        return;
      }
      send({ action: "reject", message: text });
    });
    // 見本の選び直しで、「まだ決まっていない見本」の表示を更新する。
    document.addEventListener("change", function (ev) {
      var t = ev.target;
      if (t && t.closest && t.closest(".plan-sample-review")) updateSamplesNote();
    });
    // 窓(ページ)が閉じられるとき、待受けに知らせる。待受けは、窓が閉じたと分かって、次の版を新しい窓で開く。
    window.addEventListener("pagehide", function () {
      // 版の更新の再読み込みは、窓が閉じたのではない(`bye` を送ると、その隙間に来た出し直しが、窓をもう 1 つ開く)。
      if (reloading) return;
      try {
        navigator.sendBeacon(base + "bye", "");
      } catch (_) {
        /* 知らせられなくても、待受けは、読み取りの途切れで、窓が閉じたと判断する */
      }
    });
    show("checking");
    poll();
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
    var nav = make("nav", "pv-toc");
    nav.setAttribute("aria-label", "目次");
    nav.appendChild(make("p", "pv-block-title", "目次"));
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
        if (kind) h.appendChild(make("span", "pv-badge plan-changed", kind + "(v" + from + " から)"));
      });
    }
    sel.addEventListener("change", apply);
    apply();
  }

  /**
   * 印刷の準備。閉じた `details`(要求と段の対応など)は、刷ると中身が紙に出ない。刷る前(`beforeprint`。ボタンでも
   * Ctrl+P でも発火する)に開き、刷ったあと(`afterprint`)に戻す。
   * (以前は、`段` + 数字で始まる `h2` に `plan-stage` を付けて、その前で改ページしていた。段の見出しの大半が h3 で、規則が効いて
   * いなかったので、2026-12-02 に畳んだ。docs/agents/plan-view.md「印刷」。)
   */
  function addPrintSupport() {
    var reopened = [];
    window.addEventListener("beforeprint", function () {
      reopened = [];
      Array.prototype.forEach.call(document.querySelectorAll("details"), function (d) {
        if (!d.open) {
          d.open = true;
          reopened.push(d);
        }
      });
    });
    window.addEventListener("afterprint", function () {
      reopened.forEach(function (d) {
        d.open = false;
      });
      reopened = [];
    });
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
    var tools = document.querySelector(".pv-tools");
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
    addPrintSupport();
    addDiff(heads);
    addKeys(heads);
    addApproval(addReview());
  });
})();

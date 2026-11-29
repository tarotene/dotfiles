// 撮影用の疑似の保存先とコメント(window.claude の db・comments)。合成データだけで、実際の保存先やセッションには触れない。
// 状態の撮影定義(visual.toml)の globals で挙動を選ぶ:
//   mode = "ok"(既定。書き込みが成功する) | "fail"(書き込みが拒否される)
//   comments = "available"(既定。確定の合図を送れる) | "no_session"(待っているセッションが無い) | "fail"(送れると言って、送ると失敗する)
(function () {
  var g = window.__VISUAL__ || {};
  var mode = g.mode || "ok";
  var commentsMode = g.comments || "available";
  function listen(payload) {
    return function (ok) {
      setTimeout(function () { ok(payload); }, 0);
      return function () {};
    };
  }
  var emptyDoc = { exists: false, data: function () { return null; } };
  function doc() {
    return {
      onSnapshot: listen(emptyDoc),
      set: function () { return mode === "fail" ? Promise.reject({ code: "unavailable" }) : Promise.resolve(); },
    };
  }
  var db = {
    collection: function () { return { doc: doc, onSnapshot: listen({ docs: [] }) }; },
    doc: doc,
  };
  var comments = {
    canSendToClaude: function () { return Promise.resolve(commentsMode === "no_session" ? "no_session" : "available"); },
    anchorFor: function () { return Promise.resolve({ path: "p", x: 0, y: 0 }); },
    sendToClaude: function () {
      return commentsMode === "fail" ? Promise.reject({ code: "upstream_error" }) : Promise.resolve({ threadId: "t", commentId: "c" });
    },
  };
  window.claude = { use: function (name) { return Promise.resolve(name === "comments" ? comments : db); } };
})();

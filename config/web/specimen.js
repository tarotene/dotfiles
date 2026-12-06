/*
 * 見本の動く部分: behavior.js の使い方の例(ADR-1703 D2)。インラインの `<script>` を置けない見本が、同一オリジンで読み込む。
 * 失敗は 1 回目だけ起こす(再保存・再読み込みの操作で、成功に戻れることを見せる)。
 */
(function () {
  "use strict";

  var b = window.pageBehavior;
  var byId = function (id) {
    return document.getElementById(id);
  };
  var later = function (ms, fn) {
    return new Promise(function (resolve, reject) {
      setTimeout(function () {
        try {
          resolve(fn());
        } catch (err) {
          reject(err);
        }
      }, ms);
    });
  };
  var two = function (n) {
    return ("0" + n).slice(-2);
  };

  // 明暗: 既定は OS の設定(CSS が拾う)。切り替えたら、<html> の class に書き、その選択を保存して、次に開いたときも使う。
  var root = document.documentElement;
  var setTheme = function (theme) {
    root.classList.toggle("dark", theme === "dark");
    root.classList.toggle("light", theme === "light");
  };
  var savedTheme = window.localStorage.getItem("aero-theme");
  if (savedTheme === "dark" || savedTheme === "light") {
    setTheme(savedTheme);
  }
  byId("theme-toggle").addEventListener("click", function () {
    var dark = root.classList.contains("dark") || (!root.classList.contains("light") && window.matchMedia("(prefers-color-scheme: dark)").matches);
    var next = dark ? "light" : "dark";
    setTheme(next);
    window.localStorage.setItem("aero-theme", next);
  });

  // 保存の表示
  var failNextSave = false;
  var save = b.saver(
    byId("demo-save-status"),
    function () {
      return later(400, function () {
        if (failNextSave) {
          failNextSave = false;
          throw new Error("offline");
        }
        return true;
      });
    },
    {
      labels: {
        saved: function (d) {
          return "保存済み " + two(d.getHours()) + ":" + two(d.getMinutes());
        },
      },
    }
  );
  byId("demo-save-ok").addEventListener("click", function () {
    failNextSave = false;
    save.run("ok");
  });
  byId("demo-save-fail").addEventListener("click", function () {
    failNextSave = true;
    save.run("fail");
  });

  // ショートカットのキー: ボタンにフォーカスがあるとき、Enter・Space は、ショートカットでなくボタンを押す
  var out = byId("demo-key-out");
  var say = function (name) {
    return function () {
      out.textContent = name + " のショートカットが呼ばれた";
    };
  };
  b.keyguard({ 1: say("1"), " ": say("Space"), Enter: say("Enter") });
  var clicks = 0;
  byId("demo-key-button").addEventListener("click", function () {
    clicks += 1;
    byId("demo-key-clicks").textContent = "押された回数: " + clicks;
  });

  // 確定の合図: Artifact の `comments` の代わりに、疑似を渡す。`anchorFor` の呼び出しが、操作と同じ tick で起きることを、試験が見る。
  window.__confirmCalls = { anchor: 0, send: 0 };
  var fakeComments = function (can, failFirst) {
    var failed = false;
    return {
      canSendToClaude: function () {
        return later(50, function () {
          return can;
        });
      },
      anchorFor: function () {
        window.__confirmCalls.anchor += 1;
        return later(50, function () {
          return { path: "p", x: 0, y: 0 };
        });
      },
      sendToClaude: function () {
        window.__confirmCalls.send += 1;
        return later(100, function () {
          if (failFirst && !failed) {
            failed = true;
            var err = new Error("upstream");
            err.code = "upstream_error";
            throw err;
          }
          return { threadId: "t", commentId: "c" };
        });
      },
    };
  };
  var confirmDemo = function (name, comments) {
    var c = b.confirmer(byId("demo-confirm-" + name + "-status"), {
      comments: comments,
      anchor: function () {
        return byId("demo-confirm-" + name);
      },
      text: "確定しました(見本)。",
    });
    c.check();
    byId("demo-confirm-" + name).addEventListener("click", function () {
      c.send();
    });
  };
  confirmDemo("ok", fakeComments("available", false));
  confirmDemo("none", fakeComments("no_session", false));
  confirmDemo("fail", fakeComments("available", true));

  // 読み込み中・失敗・空の出し分け
  var view = b.viewstate(byId("demo-view"), {
    labels: { empty: "まだ項目がありません。上のボタンで読み込みます。" },
  });
  view.empty();
  var failNextLoad = false;
  var render = function (items, content) {
    var ul = document.createElement("ul");
    items.forEach(function (text) {
      var li = document.createElement("li");
      li.textContent = text;
      ul.appendChild(li);
    });
    content.appendChild(ul);
  };
  var load = function (items) {
    return view.run(function () {
      return later(300, function () {
        if (failNextLoad) {
          failNextLoad = false;
          throw new Error("offline");
        }
        return items;
      });
    }, render);
  };
  byId("demo-load-ok").addEventListener("click", function () {
    failNextLoad = false;
    load(["更新手続きの確認", "フィルタの反映"]);
  });
  byId("demo-load-empty").addEventListener("click", function () {
    failNextLoad = false;
    load([]);
  });
  byId("demo-load-fail").addEventListener("click", function () {
    failNextLoad = true;
    load(["更新手続きの確認", "フィルタの反映"]);
  });
})();

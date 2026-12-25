(function () {
  "use strict";
  var $ = function (id) { return document.getElementById(id); };
  var token = localStorage.getItem("vivavox-token") || new URLSearchParams(location.search).get("token") || "";
  if (token) localStorage.setItem("vivavox-token", token);
  var recording = false;
  var startedAt = null;
  var config = null;
  var form = $("config-form");

  function headers(extra) {
    var h = extra || {};
    if (token) h["Authorization"] = "Bearer " + token;
    return h;
  }

  function api(path, opts) {
    opts = opts || {};
    opts.headers = headers(opts.headers);
    return fetch(path, opts).then(function (r) {
      if (r.status === 401) { $("token-box").hidden = false; throw new Error("token required"); }
      return r.json().then(function (body) {
        if (!r.ok) {
          var msg = body.error || r.statusText;
          if (body.problems) msg += ": " + body.problems.join("; ");
          throw new Error(msg);
        }
        return body;
      });
    });
  }

  function patch(body) {
    return api("/config", { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  }

  // The strip under the status line: a problem in red, something to know in amber.
  function say(msg, word) {
    var warn = !!word || /^recording without voice clean-up/.test(msg || "");
    $("note").hidden = !msg || msg === "token required";
    $("note-word").textContent = word || (warn ? "Note" : "Problem");
    $("note-word").className = warn ? "amb" : "bad";
    $("note-text").textContent = msg || "";
  }

  function fmtTime(s) {
    s = Math.floor(s || 0);
    var h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = s % 60;
    var mm = (h ? String(m).padStart(2, "0") : String(m));
    return (h ? h + ":" : "") + mm + ":" + String(x).padStart(2, "0");
  }

  function fmtSize(bytes) {
    var mb = bytes / 1048576;
    return mb >= 1024 ? (mb / 1024).toFixed(2) + " GB" : mb.toFixed(1) + " MB";
  }

  function baseName(path) { return String(path).split(/[\\/]/).pop(); }

  var monitoring = false;
  var devices = [];

  function setLevel(level) {
    var db = level > 0 ? 20 * Math.log10(level) : -60;
    var pct = Math.max(0, Math.min(100, (db + 60) / 60 * 100));
    $("meter-fill").style.width = pct + "%";
    $("meter-fill").className = db > -1 ? "hot" : "";
  }

  function showStatus(s) {
    recording = s.recording;
    startedAt = s.started_at ? Date.now() - s.elapsed_seconds * 1000 : null;
    $("state").textContent = recording ? "Recording" : "Idle";
    $("dot").className = "dot" + (recording ? " live" : "");
    $("elapsed").hidden = !recording;
    $("elapsed").textContent = fmtTime(s.elapsed_seconds);
    $("start").hidden = recording;
    $("stop").hidden = !recording;
    $("version").textContent = "v" + s.version;
    $("device-name").textContent = s.device || "System default input";
    $("now-box").hidden = !recording;
    if (recording && s.file) {
      $("now-name").textContent = baseName(s.file);
      $("now-time").textContent = "since " + new Date(s.started_at).toLocaleTimeString();
      $("now-sub").textContent = s.file;
    }
    monitoring = s.monitoring;
    $("desktop-pane").hidden = !s.desktop;
    if (!recording && !monitoring) setLevel(0);
    if (s.last_error) say(s.last_error);
    else if (s.input_error && !recording) say("The input cannot be opened: " + s.input_error, "Input");
    else say("");
  }

  setInterval(function () {
    if (recording && startedAt) $("elapsed").textContent = fmtTime((Date.now() - startedAt) / 1000);
  }, 500);

  function refreshStatus() { return api("/status").then(showStatus).catch(function (e) { say(e.message); }); }

  function loadDevices() {
    return Promise.all([api("/devices"), api("/config")]).then(function (r) {
      var sel = $("device");
      sel.innerHTML = "";
      var def = document.createElement("option");
      def.value = ""; def.textContent = "System default";
      sel.appendChild(def);
      r[0].devices.forEach(function (d) {
        var o = document.createElement("option");
        o.value = d.name;
        o.textContent = d.name + (d.is_default ? " (default)" : "");
        sel.appendChild(o);
      });
      sel.value = r[1].device || "";
      devices = r[0].devices;
      showInputs(r[1]);
    }).catch(function (e) { say(e.message); });
  }

  // Which of the device's inputs to record: a mono feed is often on input 1 only,
  // and a sound desk may send the sermon on inputs 3 and 4.
  function showInputs(c) {
    var name = c.device, dev = null;
    devices.forEach(function (d) { if (name ? d.name === name : d.is_default) dev = d; });
    var n = Math.min(dev && dev.channels ? dev.channels : 0, 32);
    var sel = $("inputs");
    var opts = [["[]", c.channels === 1 ? "All its inputs, mixed" : "Its first two inputs"]];
    var k;
    if (c.channels === 2) for (k = 1; k < n; k += 2) opts.push(["[" + k + "," + (k + 1) + "]", "Inputs " + k + " and " + (k + 1)]);
    for (k = 1; k <= n; k++) opts.push(["[" + k + "]", "Input " + k + (c.channels === 2 ? " only, on both sides" : " only")]);
    var now = JSON.stringify(c.input_channels || []);
    if (!opts.some(function (o) { return o[0] === now; })) opts.push([now, "Inputs " + c.input_channels.join(", ")]);
    sel.innerHTML = "";
    opts.forEach(function (o) { sel.appendChild(new Option(o[1], o[0])); });
    sel.value = now;
    document.querySelectorAll(".inputs-row").forEach(function (e) { e.hidden = n < 2 && now === "[]"; });
  }

  function fileUrl(name) {
    return "/recordings/" + encodeURIComponent(name) + (token ? "?token=" + encodeURIComponent(token) : "");
  }

  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }

  // One recording as a row: its name and time, then what became of it.
  function recordingItem(f, names) {
    var ext = f.name.split(".").pop().toUpperCase();
    var stem = f.name.replace(/\.[^.]+$/, "");
    var item = el("div", "item" + (f.partial ? " wait" : ""));
    var row = el("div", "row");
    row.appendChild(el("span", "what", f.name));
    row.appendChild(el("span", "muted", new Date(f.modified).toLocaleString()));
    item.appendChild(row);
    var sub = el("div", "sub");
    sub.appendChild(f.partial ? el("span", "amb", "Unfinished") : el("span", "ok", "Saved"));
    sub.appendChild(document.createTextNode(" " + fmtSize(f.size_bytes) + (f.partial ? ", repaired when VivaVox next starts" : "")));
    sub.appendChild(el("span", "tag", ext));
    if (/-raw$/.test(stem)) sub.appendChild(el("span", "tag", "Raw"));
    else if (names[stem + "-raw"]) sub.appendChild(el("span", "tag", "Cleaned"));
    item.appendChild(sub);
    if (f.partial) return item;

    var acts = el("div", "acts");
    var play = el("button", "btn", "Play");
    play.type = "button";
    play.onclick = function () {
      var old = item.querySelector("audio");
      if (old) { old.remove(); play.textContent = "Play"; return; }
      var a = el("audio");
      a.controls = true; a.autoplay = true; a.src = fileUrl(f.name);
      item.appendChild(a);
      play.textContent = "Close player";
    };
    var save = el("a", "btn", "Download");
    save.href = fileUrl(f.name); save.download = f.name;
    var del = el("button", "btn", "Delete");
    del.type = "button";
    del.onclick = function () {
      if (!del.classList.contains("sure")) {
        del.classList.add("sure"); del.textContent = "Delete for good";
        setTimeout(function () { del.classList.remove("sure"); del.textContent = "Delete"; }, 4000);
        return;
      }
      api("/recordings/" + encodeURIComponent(f.name), { method: "DELETE" }).then(loadRecordings).catch(function (e) { say(e.message); });
    };
    acts.appendChild(play); acts.appendChild(save); acts.appendChild(del);
    item.appendChild(acts);
    return item;
  }

  function loadRecordings() {
    return api("/recordings").then(function (r) {
      var names = {};
      r.recordings.forEach(function (f) { names[f.name.replace(/\.[^.]+$/, "")] = true; });
      [["recordings", r.recordings], ["latest", r.recordings.slice(0, 4)]].forEach(function (p) {
        var box = $(p[0]);
        box.innerHTML = "";
        if (!p[1].length) { box.appendChild(el("div", "empty", "No recordings yet.")); return; }
        p[1].forEach(function (f) { box.appendChild(recordingItem(f, names)); });
      });
    }).catch(function (e) { say(e.message); });
  }

  var fields = ["channels", "monitor", "start_at_login", "sample_rate", "format", "mp3_bitrate_kbps", "voice_cleanup", "keep_raw", "output_dir", "filename_pattern", "max_minutes", "min_free_mb", "bind", "token", "webhook_url", "ffmpeg_path"];
  var numeric = ["channels", "sample_rate", "mp3_bitrate_kbps", "max_minutes", "min_free_mb"];
  var booleans = ["voice_cleanup", "keep_raw", "monitor", "start_at_login"];
  var hookBoxes = document.querySelectorAll("#webhook-events input");

  // What depends on another setting: the MP3 bit rate, and keeping the raw file.
  function dependents() {
    var mp3 = form.elements.format.value === "mp3";
    document.querySelectorAll(".mp3-only").forEach(function (e) { e.hidden = !mp3; });
    $("keep-raw-seg").classList.toggle("off", form.elements.voice_cleanup.value !== "true");
  }

  function showSummary(c) {
    config = c;
    var ch = c.channels === 1 ? "mono" : "stereo";
    var fmt = c.format.toUpperCase() + (c.format === "mp3" ? " " + c.mp3_bitrate_kbps + " kbit/s" : "");
    $("sum-format").textContent = fmt + ", " + ch + ", " + c.sample_rate + " Hz";
    $("format-name").textContent = fmt + ", " + ch;
    $("sum-cleanup").textContent = !c.voice_cleanup ? "Off" : (c.keep_raw ? "On, and the raw recording is kept" : "On, cleaned file only");
    $("sum-folder").textContent = c.output_dir;
    showInputs(c);
  }

  function loadConfig() {
    return api("/config").then(function (c) {
      fields.forEach(function (k) {
        var f = form.elements[k];
        if (!f) return;
        var v = String(c[k]);
        // A sample rate set in the file that the list does not offer.
        if (f.tagName === "SELECT" && !Array.prototype.some.call(f.options, function (o) { return o.value === v; })) {
          f.appendChild(new Option(v, v));
        }
        f.value = v;
      });
      hookBoxes.forEach(function (b) { b.checked = c.webhook_events.indexOf(b.value) >= 0; });
      $("config-path").textContent = "Saved in " + c.config_path;
      dependents();
      showSummary(c);
    }).catch(function (e) { say(e.message); });
  }

  form.addEventListener("change", dependents);
  form.addEventListener("input", function () { $("save-note").textContent = ""; });

  $("pattern-chips").onclick = function (ev) {
    if (ev.target.tagName !== "SPAN") return;
    var f = form.elements.filename_pattern;
    f.value += ev.target.textContent;
    f.focus();
  };

  $("start").onclick = function () { api("/start", { method: "POST" }).then(function (r) { showStatus(r.status); }).catch(function (e) { say(e.message); }); };
  $("stop").onclick = function () {
    api("/stop", { method: "POST" }).then(function (r) { showStatus(r.status); loadRecordings(); }).catch(function (e) { say(e.message); });
  };
  $("device").onchange = function () {
    patch({ device: $("device").value }).then(function () { refreshStatus(); }).catch(function (e) { say(e.message); });
  };
  $("inputs").onchange = function () {
    patch({ input_channels: JSON.parse($("inputs").value) }).then(function () { refreshStatus(); }).catch(function (e) { say(e.message); });
  };
  $("device-refresh").onclick = loadDevices;
  $("token-save").onclick = function () {
    token = $("token").value.trim();
    localStorage.setItem("vivavox-token", token);
    $("token-box").hidden = true;
    loadAll(); connectEvents();
  };

  form.onsubmit = function (ev) {
    ev.preventDefault();
    var body = {};
    fields.forEach(function (k) {
      var v = form.elements[k].value;
      body[k] = numeric.indexOf(k) >= 0 ? Number(v) : booleans.indexOf(k) >= 0 ? v === "true" : v;
    });
    body.webhook_events = [];
    hookBoxes.forEach(function (b) { if (b.checked) body.webhook_events.push(b.value); });
    patch(body)
      .then(function (c) {
        $("save-note").textContent = c.restart_needed ? "Saved. Restart VivaVox for the new listen address." : "Saved.";
        if (body.token !== token) { token = body.token; localStorage.setItem("vivavox-token", token); }
        showSummary(c);
        refreshStatus(); loadRecordings();
      })
      .catch(function (e) { $("save-note").textContent = ""; say(e.message); });
  };

  // The three places, by the address after the #.
  function showTab() {
    var want = location.hash.slice(1);
    var tabs = document.querySelectorAll(".tab");
    if (!$("tab-" + want)) want = "record";
    tabs.forEach(function (t) {
      var on = t.dataset.tab === want;
      t.classList.toggle("on", on);
      $("tab-" + t.dataset.tab).hidden = !on;
    });
    if (want === "settings") loadConfig();
  }
  window.addEventListener("hashchange", showTab);

  var ws;
  function connectEvents() {
    if (ws) { ws.onclose = null; try { ws.close(); } catch (e) {} }
    var proto = location.protocol === "https:" ? "wss://" : "ws://";
    ws = new WebSocket(proto + location.host + "/events" + (token ? "?token=" + encodeURIComponent(token) : ""));
    ws.onmessage = function (m) {
      var ev = JSON.parse(m.data);
      if (ev.type === "level") setLevel(ev.level);
      else if (ev.type === "state") showStatus(ev.status);
      else if (ev.type === "finished") loadRecordings();
      else if (ev.type === "config") api("/config").then(showSummary).catch(function () {});
    };
    ws.onclose = function () { if (!away()) setTimeout(connectEvents, 3000); };
  }

  // The input is listened to for the level meter only while this connection is
  // open, so it is closed when nobody can see the page.
  // The desktop app says when its window is hidden in the tray; a browser says
  // when the page is.
  var appHidden = !!window.__vivavoxHidden;
  function away() { return document.hidden || appHidden; }
  function seen() {
    if (away()) { if (ws) ws.close(); }
    else { connectEvents(); refreshStatus(); loadRecordings(); }
  }
  document.addEventListener("visibilitychange", seen);
  window.vivavoxShown = function (yes) { appHidden = !yes; seen(); };

  function loadAll() { refreshStatus(); loadDevices(); loadRecordings(); loadConfig(); }
  showTab(); loadAll();
  if (!away()) connectEvents();
  setInterval(refreshStatus, 5000);
})();

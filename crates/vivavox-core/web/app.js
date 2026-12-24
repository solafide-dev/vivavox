(function () {
  "use strict";
  var $ = function (id) { return document.getElementById(id); };
  var token = localStorage.getItem("vivavox-token") || new URLSearchParams(location.search).get("token") || "";
  if (token) localStorage.setItem("vivavox-token", token);
  var recording = false;
  var startedAt = null;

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

  function say(msg) { $("message").textContent = msg || ""; }

  function fmtTime(s) {
    s = Math.floor(s || 0);
    var h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = s % 60;
    var mm = (h ? String(m).padStart(2, "0") : String(m));
    return (h ? h + ":" : "") + mm + ":" + String(x).padStart(2, "0");
  }

  function setLevel(level) {
    var db = level > 0 ? 20 * Math.log10(level) : -60;
    var pct = Math.max(0, Math.min(100, (db + 60) / 60 * 100));
    $("meter-fill").style.width = pct + "%";
  }

  function showStatus(s) {
    recording = s.recording;
    startedAt = s.started_at ? Date.now() - s.elapsed_seconds * 1000 : null;
    $("state").textContent = s.state;
    $("state").className = "state " + s.state;
    $("elapsed").textContent = fmtTime(s.elapsed_seconds);
    $("file").textContent = s.file ? s.file : (s.last_recording ? "Last: " + s.last_recording.path : "");
    $("start").disabled = recording;
    $("stop").disabled = !recording;
    $("version").textContent = "v" + s.version;
    if (!recording) setLevel(0);
    if (s.last_error) say(s.last_error);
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
    }).catch(function (e) { say(e.message); });
  }

  function loadRecordings() {
    return api("/recordings").then(function (r) {
      var ul = $("recordings");
      ul.innerHTML = "";
      if (!r.recordings.length) { ul.innerHTML = "<li class='muted'>No recordings yet.</li>"; return; }
      r.recordings.forEach(function (f) {
        var li = document.createElement("li");
        var mb = (f.size_bytes / 1048576).toFixed(1);
        li.textContent = f.name + "  (" + mb + " MB, " + new Date(f.modified).toLocaleString() + ")" + (f.partial ? " [unfinished]" : "");
        ul.appendChild(li);
      });
    }).catch(function (e) { say(e.message); });
  }

  var numeric = ["channels", "sample_rate", "mp3_bitrate_kbps", "max_minutes", "min_free_mb"];

  function loadConfig() {
    return api("/config").then(function (c) {
      var form = $("config-form");
      Object.keys(c).forEach(function (k) {
        var el = form.elements[k];
        if (!el) return;
        if (el.type === "checkbox") el.checked = c[k]; else el.value = c[k];
      });
      $("config-path").textContent = "Saved in " + c.config_path;
    }).catch(function (e) { say(e.message); });
  }

  $("start").onclick = function () { say(""); api("/start", { method: "POST" }).then(function (r) { showStatus(r.status); }).catch(function (e) { say(e.message); }); };
  $("stop").onclick = function () {
    say("");
    api("/stop", { method: "POST" }).then(function (r) { showStatus(r.status); loadRecordings(); }).catch(function (e) { say(e.message); });
  };
  $("device").onchange = function () {
    api("/config", { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ device: $("device").value }) })
      .then(function () { say(""); }).catch(function (e) { say(e.message); });
  };
  $("device-refresh").onclick = loadDevices;
  $("token-save").onclick = function () {
    token = $("token").value.trim();
    localStorage.setItem("vivavox-token", token);
    $("token-box").hidden = true;
    refreshStatus(); loadDevices(); loadRecordings(); loadConfig(); connectEvents();
  };

  $("config-form").onsubmit = function (ev) {
    ev.preventDefault();
    var form = ev.target, body = {};
    ["channels", "sample_rate", "format", "mp3_bitrate_kbps", "voice_cleanup", "keep_raw", "output_dir", "filename_pattern", "max_minutes", "min_free_mb", "bind", "token", "webhook_url", "ffmpeg_path"].forEach(function (k) {
      var el = form.elements[k];
      if (el.type === "checkbox") { body[k] = el.checked; return; }
      var v = el.value;
      body[k] = numeric.indexOf(k) >= 0 ? Number(v) : v;
    });
    api("/config", { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) })
      .then(function (c) {
        say(c.restart_needed ? "Saved. Restart VivaVox for the new listen address." : "Saved.");
        if (body.token !== token) { token = body.token; localStorage.setItem("vivavox-token", token); }
        loadDevices(); loadRecordings();
      })
      .catch(function (e) { say(e.message); });
  };

  var ws;
  function connectEvents() {
    if (ws) { try { ws.close(); } catch (e) {} }
    var proto = location.protocol === "https:" ? "wss://" : "ws://";
    ws = new WebSocket(proto + location.host + "/events" + (token ? "?token=" + encodeURIComponent(token) : ""));
    ws.onmessage = function (m) {
      var ev = JSON.parse(m.data);
      if (ev.type === "level") setLevel(ev.level);
      else if (ev.type === "state") showStatus(ev.status);
      else if (ev.type === "finished") loadRecordings();
    };
    ws.onclose = function () { setTimeout(connectEvents, 3000); };
  }

  refreshStatus(); loadDevices(); loadRecordings(); loadConfig(); connectEvents();
  setInterval(refreshStatus, 5000);
})();

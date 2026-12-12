// Invntr site: theme switch, the journal tape printing once, copy buttons, filters, the call builder.
(function () {
  var reduce = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  // Theme: follows the system until the person picks one.
  var btn = document.getElementById("theme");
  function current() {
    var t = document.documentElement.dataset.theme;
    if (t) return t;
    return window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  function label() { if (btn) btn.textContent = current() === "dark" ? "Light" : "Dark"; }
  label();
  if (btn) btn.addEventListener("click", function () {
    var next = current() === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = next;
    try { localStorage.setItem("bench-theme", next); } catch (e) {}
    label();
  });

  // The tape prints once, line by line. Without JS or with reduced motion it is simply shown.
  var tape = document.querySelector(".tape");
  if (tape && !reduce) {
    var lines = Array.prototype.slice.call(tape.querySelectorAll(".ln"));
    tape.classList.add("typing");
    var i = 0;
    (function next() {
      if (i > 0) lines[i - 1].classList.remove("last");
      if (i >= lines.length) { tape.classList.remove("typing"); return; }
      var ln = lines[i++];
      ln.classList.add("on", "last");
      var pause = ln.classList.contains("cmd") ? 520 : (ln.classList.contains("admit") ? 420 : 170);
      setTimeout(next, pause);
    })();
  }

  // Copy buttons.
  document.querySelectorAll(".copy").forEach(function (b) {
    b.addEventListener("click", function () {
      var text = b.parentElement.querySelector("code").innerText;
      var done = function () { b.textContent = "Copied"; setTimeout(function () { b.textContent = "Copy"; }, 1400); };
      if (navigator.clipboard) navigator.clipboard.writeText(text).then(done, function () { b.textContent = "Select and copy"; });
      else b.textContent = "Select and copy";
    });
  });

  // Filters: instruments and MCP tools.
  function wire(inputId, rowsSel, countSel, noun) {
    var input = document.getElementById(inputId);
    if (!input) return;
    var rows = Array.prototype.slice.call(document.querySelectorAll(rowsSel));
    var count = countSel && document.querySelector(countSel);
    input.addEventListener("input", function () {
      var words = input.value.trim().toLowerCase().split(/\s+/).filter(Boolean);
      var shown = 0;
      rows.forEach(function (r) {
        var t = (r.getAttribute("data-text") || r.textContent).toLowerCase();
        var ok = words.every(function (w) { return t.indexOf(w) >= 0; });
        r.hidden = !ok;
        if (ok) shown++;
      });
      document.querySelectorAll(".inv-group").forEach(function (g) {
        g.hidden = !g.querySelector("tbody tr:not([hidden])");
      });
      if (count) count.textContent = words.length ? shown + " of " + rows.length + " " + noun : "";
    });
  }
  wire("inv-filter", ".inventory tbody tr", ".filter-count", "instruments");
  wire("tool-filter", "table.tools tbody tr", null, "tools");

  // Call builder on instrument pages.
  var b = document.querySelector(".builder");
  if (b) {
    var name = b.getAttribute("data-inst");
    var inputs = Array.prototype.slice.call(b.querySelectorAll("[data-arg]"));
    var cli = b.querySelector(".cli-out"), mcp = b.querySelector(".mcp-out");
    // A value goes to the shell as typed: anything but plain characters is put in single quotes, so zsh and bash
    // pass it unchanged (no globbing of [ ] * ?, no ( ) | ; & < > $, line breaks kept).
    var shq = function (v) { return /^[A-Za-z0-9_.,:\/=@+%-]+$/.test(v) ? v : "'" + v.replace(/'/g, "'\\''") + "'"; };
    var update = function () {
      var parts = ["invntr run " + name], args = {};
      inputs.forEach(function (i) {
        var k = i.getAttribute("data-arg"), v = i.value.trim(), type = i.getAttribute("data-type");
        if (v === "") return;
        // The kernel reads key=value as JSON when it can: a text input that would read as a number, true, a list
        // or the like goes as a JSON string, so y_unit=1 stays the text "1".
        var arg = v;
        if (type === "string") { try { JSON.parse(v); arg = JSON.stringify(v); } catch (e) { arg = v; } }
        parts.push(k + "=" + shq(arg));
        args[k] = type === "string" ? v : (!isNaN(Number(v)) ? Number(v) : v);
      });
      cli.textContent = parts.join(" ");
      mcp.textContent = JSON.stringify({ tool: "run_" + name, arguments: args }, null, 2);
    };
    inputs.forEach(function (i) { i.addEventListener("input", update); });
    update();
  }

  // HUD panels: needles settle into their tolerance bands, curves draw on, gears turn. Once, when seen.
  var huds = Array.prototype.slice.call(document.querySelectorAll(".hud[data-anim]"));
  function ease(t) { var c = 1.4; return 1 + (c + 1) * Math.pow(t - 1, 3) + c * Math.pow(t - 1, 2); }
  function lock(fig) {
    var chks = Array.prototype.slice.call(fig.querySelectorAll(".chk"));
    if (reduce) { chks.forEach(function (c) { c.classList.add("locked"); }); return; }
    fig.classList.add("armed");
    chks.forEach(function (c, k) {
      var m = c.querySelector(".g-mark");
      if (!m) return;
      var from = parseFloat(m.getAttribute("data-from")), to = parseFloat(m.getAttribute("data-x"));
      m.setAttribute("x1", from); m.setAttribute("x2", from);
      setTimeout(function () {
        var t0 = performance.now();
        (function step(now) {
          var t = Math.min(1, (now - t0) / 750), x = from + (to - from) * ease(t);
          m.setAttribute("x1", x); m.setAttribute("x2", x);
          if (t < 1) requestAnimationFrame(step); else c.classList.add("locked");
        })(t0);
      }, 220 + k * 160);
    });
  }
  function draw(fig) {
    var lines = Array.prototype.slice.call(fig.querySelectorAll(".plot polyline"));
    var pips = Array.prototype.slice.call(fig.querySelectorAll(".pip, .mk, .tick.hi"));
    if (reduce) return;
    pips.forEach(function (p) { p.style.opacity = 0; p.style.transition = "opacity .5s"; });
    lines.forEach(function (l) {
      var n = l.getTotalLength ? l.getTotalLength() : 1000;
      var dashed = l.classList.contains("ghost");
      l.style.strokeDasharray = n; l.style.strokeDashoffset = n;
      l.getBoundingClientRect();
      l.style.transition = "stroke-dashoffset 2.4s cubic-bezier(.4,.0,.2,1)";
      l.style.strokeDashoffset = 0;
      if (dashed) setTimeout(function () { l.style.strokeDasharray = ""; }, 2500);
    });
    setTimeout(function () { pips.forEach(function (p) { p.style.opacity = 1; }); }, 2300);
  }
  function gears(fig) {
    var spins = Array.prototype.slice.call(fig.querySelectorAll(".spin"));
    var set = function (a) { spins.forEach(function (g) {
      var r = parseFloat(g.getAttribute("data-ratio")), ph = parseFloat(g.getAttribute("data-phase"));
      g.setAttribute("transform", "rotate(" + (a * r + ph) + ")"); }); };
    set(0);
    if (reduce) return;
    var visible = true, t0 = performance.now();
    new IntersectionObserver(function (es) { visible = es[0].isIntersecting; }).observe(fig);
    (function tick(now) { if (visible) set(((now - t0) / 1000) * 24); requestAnimationFrame(tick); })(t0);
  }
  var runners = { lock: lock, draw: draw, gears: gears };
  if ("IntersectionObserver" in window) {
    var io = new IntersectionObserver(function (es) {
      es.forEach(function (e) { if (e.isIntersecting) { io.unobserve(e.target); runners[e.target.getAttribute("data-anim")](e.target); } });
    }, { threshold: 0.25 });
    huds.forEach(function (h) { io.observe(h); });
  } else {
    huds.forEach(function (h) { runners[h.getAttribute("data-anim")](h); });
  }

  // Home: turntables of real renders (auto-turn, drag, arrow keys), tabs between subjects.
  document.documentElement.classList.add("js");
  var views = Array.prototype.slice.call(document.querySelectorAll(".spin-view"));
  views.forEach(function (v) {
    var n = parseInt(v.getAttribute("data-frames"), 10), base = v.getAttribute("data-base"), img = v.querySelector("img");
    var frames = [], loaded = false, f = parseInt(v.getAttribute("data-start") || "0", 10), drag = null, last = 0, auto = !reduce;
    function load() { if (loaded) return; loaded = true;
      for (var k = 0; k < n; k++) { var im = new Image(); im.src = base + (k < 10 ? "0" : "") + k + ".webp"; frames.push(im); } }
    function show(k) { f = ((k % n) + n) % n; img.src = base + (f < 10 ? "0" : "") + f + ".webp"; }
    v._load = load;
    v.addEventListener("pointerdown", function (e) { load(); auto = false; drag = e.clientX; v.setPointerCapture(e.pointerId); });
    v.addEventListener("pointermove", function (e) { if (drag === null) return; var d = e.clientX - drag;
      if (Math.abs(d) > 12) { show(f - Math.sign(d)); drag = e.clientX; } });
    v.addEventListener("pointerup", function () { drag = null; });
    v.addEventListener("keydown", function (e) { if (e.key === "ArrowLeft") { auto = false; load(); show(f - 1); }
      if (e.key === "ArrowRight") { auto = false; load(); show(f + 1); } });
    (function tick(now) {
      if (auto && !v.closest("[hidden]") && now - last > 110) { load(); if (frames.length && frames[(f + 1) % n].complete) show(f + 1); last = now; }
      requestAnimationFrame(tick);
    })(0);
  });
  if (views[0]) views[0]._load();
  var stTabs = Array.prototype.slice.call(document.querySelectorAll(".st-tab"));
  stTabs.forEach(function (t) {
    t.addEventListener("click", function () {
      var id = t.getAttribute("data-st");
      stTabs.forEach(function (x) { x.setAttribute("aria-selected", x === t ? "true" : "false"); });
      document.querySelectorAll(".st-pane").forEach(function (p) { p.hidden = p.getAttribute("data-st") !== id; });
    });
  });

  // Count-up for the hero numbers, once.
  document.querySelectorAll("[data-count]").forEach(function (el) {
    if (reduce) return;
    var to = parseInt(el.getAttribute("data-count"), 10), t0 = performance.now();
    (function step(now) { var t = Math.min(1, (now - t0) / 1400), e = 1 - Math.pow(1 - t, 3);
      el.textContent = Math.round(to * e); if (t < 1) requestAnimationFrame(step); })(t0);
  });

  // Gallery tiles come in once, as they reach the screen.
  if ("IntersectionObserver" in window && !reduce) {
    var ro = new IntersectionObserver(function (es) { es.forEach(function (e, k) {
      if (e.isIntersecting) { var el = e.target; setTimeout(function () { el.classList.add("in"); }, (k % 6) * 70); ro.unobserve(el); } }); }, { threshold: 0.15 });
    document.querySelectorAll(".reveal").forEach(function (el) { ro.observe(el); });
  } else {
    document.querySelectorAll(".reveal").forEach(function (el) { el.classList.add("in"); });
  }

  // Papers: interactive receipt drawer backed by embedded journaled JSON.
  var rDataEl = document.getElementById("paper-receipts");
  var rDrawer = document.getElementById("rdrawer");
  var rBack = document.getElementById("rdrawer-backdrop");
  if (rDataEl && rDrawer && rBack) {
    var receipts = {};
    try { receipts = JSON.parse(rDataEl.textContent); } catch (e) {}
    var activeChip = null;
    var rdId = document.getElementById("rd-id");
    var rdVerdict = document.getElementById("rd-verdict");
    var rdTitle = document.getElementById("rd-title");
    var rdTake = document.getElementById("rd-takeaway");
    var rdMeta = document.getElementById("rd-meta");
    var rdFilesWrap = document.getElementById("rd-files-wrap");
    var rdFiles = document.getElementById("rd-files");
    var rdInputs = document.getElementById("rd-inputs");
    var rdValues = document.getElementById("rd-values");
    var rdClose = document.getElementById("rd-close");

    function closeDrawer() {
      rDrawer.hidden = true;
      rBack.hidden = true;
      if (activeChip) { activeChip.setAttribute("aria-expanded", "false"); activeChip.focus(); activeChip = null; }
    }
    function openReceipt(rid, trigger) {
      var r = receipts[rid];
      if (!r) return;
      if (activeChip) activeChip.setAttribute("aria-expanded", "false");
      activeChip = trigger;
      if (activeChip) activeChip.setAttribute("aria-expanded", "true");
      rdId.textContent = r.id;
      rdVerdict.textContent = r.verdict;
      rdVerdict.className = "rd-verdict" + (r.verdict === "DISCREPANCY" ? " is-disc" : (r.verdict === "CAVEAT" ? " is-cav" : ""));
      rdTitle.textContent = r.title;
      rdTake.textContent = r.takeaway;

      var metaRows = [
        ["Instrument", r.instrument + (r.version ? " v" + r.version : "")],
        ["Sandbox", r.sandbox || "kernel"],
        ["Duration", r.duration_s != null ? Math.round(r.duration_s * 1000) + " ms" : "instant"],
        ["Output SHA-256", r.output_hash ? r.output_hash.slice(0, 16) + "…" : "—"]
      ];
      if (r.instrument_hash) metaRows.push(["Instrument SHA-256", r.instrument_hash.slice(0, 16) + "…"]);
      rdMeta.innerHTML = metaRows.map(function (kv) {
        return "<div><dt>" + kv[0] + "</dt><dd>" + kv[1] + "</dd></div>";
      }).join("");

      var fileKeys = r.files ? Object.keys(r.files) : [];
      if (fileKeys.length) {
        rdFilesWrap.hidden = false;
        rdFiles.textContent = fileKeys.map(function (k) { return k + "  " + r.files[k]; }).join("\n");
      } else {
        rdFilesWrap.hidden = true;
      }
      rdInputs.textContent = JSON.stringify(r.inputs || {}, null, 2);
      rdValues.textContent = JSON.stringify(r.values || {}, null, 2);

      rBack.hidden = false;
      rDrawer.hidden = false;
      rdClose.focus();
    }
    document.querySelectorAll(".rchip[data-receipt]").forEach(function (ch) {
      ch.setAttribute("aria-expanded", "false");
      ch.addEventListener("click", function () { openReceipt(ch.getAttribute("data-receipt"), ch); });
    });
    rdClose.addEventListener("click", closeDrawer);
    rBack.addEventListener("click", closeDrawer);
    document.addEventListener("keydown", function (e) { if (e.key === "Escape" && !rDrawer.hidden) closeDrawer(); });
  }
})();

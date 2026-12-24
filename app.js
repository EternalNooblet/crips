/* crips.website — interactions and hero prism canvas */
(() => {
  "use strict";

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
  const liveRegion = $("#live-region");

  const announce = (message) => {
    if (!liveRegion) return;
    liveRegion.textContent = "";
    window.setTimeout(() => {
      liveRegion.textContent = message;
    }, 30);
  };

  /* ─── Header scroll state ─────────────────────────────────────────── */
  const header = $("#site-header");
  const syncHeader = () => {
    if (header) header.classList.toggle("is-scrolled", window.scrollY > 24);
  };
  syncHeader();
  window.addEventListener("scroll", syncHeader, { passive: true });

  /* ─── Mobile menu ─────────────────────────────────────────────────── */
  const menuToggle = $(".menu-toggle");
  const mobileMenu = $("#mobile-menu");
  const setMenu = (open) => {
    if (!menuToggle || !mobileMenu) return;
    menuToggle.setAttribute("aria-expanded", String(open));
    menuToggle.setAttribute("aria-label", open ? "Close menu" : "Open menu");
    mobileMenu.hidden = !open;
    document.body.classList.toggle("menu-open", open);
  };
  if (menuToggle && mobileMenu) {
    setMenu(false);
    menuToggle.addEventListener("click", () => {
      setMenu(menuToggle.getAttribute("aria-expanded") !== "true");
    });
    $$("a", mobileMenu).forEach((link) => {
      link.addEventListener("click", () => setMenu(false));
    });
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && menuToggle.getAttribute("aria-expanded") === "true") {
        setMenu(false);
        menuToggle.focus();
      }
    });
    window.addEventListener("resize", () => {
      if (window.innerWidth > 960) setMenu(false);
    });
  }

  /* ─── Scroll reveal ───────────────────────────────────────────────── */
  const revealEls = $$(".reveal");
  if (reducedMotion.matches || !("IntersectionObserver" in window)) {
    revealEls.forEach((el) => el.classList.add("in-view"));
  } else {
    const revealObserver = new IntersectionObserver(
      (entries, observer) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          entry.target.classList.add("in-view");
          observer.unobserve(entry.target);
        });
      },
      { threshold: 0.1, rootMargin: "0px 0px -7% 0px" }
    );
    revealEls.forEach((el) => revealObserver.observe(el));
  }

  /* ─── Metric count-up ─────────────────────────────────────────────── */
  const counters = $$("[data-count]");
  const runCounter = (el) => {
    if (el.dataset.counted === "true") return;
    el.dataset.counted = "true";
    const target = parseFloat(el.dataset.count || "0");
    const decimals = parseInt(el.dataset.decimals || "0", 10);
    if (reducedMotion.matches) {
      el.textContent = target.toFixed(decimals);
      return;
    }
    const duration = 1250;
    const start = performance.now();
    const tick = (now) => {
      const progress = Math.min((now - start) / duration, 1);
      const eased = 1 - Math.pow(1 - progress, 3);
      el.textContent = (target * eased).toFixed(decimals);
      if (progress < 1) requestAnimationFrame(tick);
      else el.textContent = target.toFixed(decimals);
    };
    requestAnimationFrame(tick);
  };
  if (reducedMotion.matches || !("IntersectionObserver" in window)) {
    counters.forEach(runCounter);
  } else {
    const counterObserver = new IntersectionObserver(
      (entries, observer) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          runCounter(entry.target);
          observer.unobserve(entry.target);
        });
      },
      { threshold: 0.55 }
    );
    counters.forEach((el) => counterObserver.observe(el));
  }

  /* ─── Editor tabs ─────────────────────────────────────────────────── */
  const editor = $("[data-editor]");
  const tabs = editor ? $$('[role="tab"]', editor) : [];
  const panels = editor ? $$('[role="tabpanel"]', editor) : [];

  const replayPanel = (panel) => {
    if (!panel) return;
    panel.classList.remove("is-replaying");
    void panel.offsetWidth;
    panel.classList.add("is-replaying");
    window.setTimeout(() => panel.classList.remove("is-replaying"), 1200);
  };

  const activateTab = (tab, { focus = false, replay = true } = {}) => {
    if (!tab || !editor) return;
    tabs.forEach((item) => {
      const selected = item === tab;
      item.classList.toggle("is-active", selected);
      item.setAttribute("aria-selected", String(selected));
      item.tabIndex = selected ? 0 : -1;
    });
    const panelId = tab.getAttribute("aria-controls");
    panels.forEach((panel) => {
      const selected = panel.id === panelId;
      panel.hidden = !selected;
      if (selected && replay) {
        panel.classList.remove("is-replaying");
        void panel.offsetWidth;
      }
    });
    if (focus) tab.focus();
    if (replay) {
      const activePanel = editor.querySelector(".tab-panel:not([hidden])");
      window.setTimeout(() => replayPanel(activePanel), 40);
    }
  };

  if (tabs.length) {
    tabs.forEach((tab, index) => {
      tab.addEventListener("click", () => activateTab(tab));
      tab.addEventListener("keydown", (event) => {
        let nextIndex = null;
        if (event.key === "ArrowRight") nextIndex = (index + 1) % tabs.length;
        if (event.key === "ArrowLeft") nextIndex = (index - 1 + tabs.length) % tabs.length;
        if (event.key === "Home") nextIndex = 0;
        if (event.key === "End") nextIndex = tabs.length - 1;
        if (nextIndex === null) return;
        event.preventDefault();
        activateTab(tabs[nextIndex], { focus: true });
      });
    });

    // Footer links that jump to a specific example tab.
    $$("[data-open-tab]").forEach((link) => {
      link.addEventListener("click", () => {
        const key = link.dataset.openTab;
        const tab = $(`#tab-${key}`, editor);
        if (tab) activateTab(tab, { replay: false });
      });
    });
  }

  /* ─── Editor "Run" ────────────────────────────────────────────────── */
  const runButton = $("[data-run]");
  let runTimer = null;
  if (runButton && editor) {
    runButton.addEventListener("click", () => {
      if (runButton.classList.contains("is-running")) return;
      const panel = editor.querySelector(".tab-panel:not([hidden])");
      if (!panel) return;
      const status = $("[data-status]", panel);
      const statusText = status ? $(".status-text", status) : null;
      const runtime = status?.dataset.runtime || "finished in 38 ms";
      runButton.classList.add("is-running");
      editor.classList.add("is-running");
      if (status) status.classList.add("is-running");
      if (statusText) statusText.textContent = "running…";
      window.clearTimeout(runTimer);
      runTimer = window.setTimeout(() => {
        runButton.classList.remove("is-running");
        editor.classList.remove("is-running");
        if (status) status.classList.remove("is-running");
        if (statusText) statusText.textContent = runtime;
        replayPanel(panel);
        announce(`Program finished. ${runtime}`);
      }, 680);
    });
  }

  /* ─── Copy buttons ────────────────────────────────────────────────── */
  const fallbackCopy = (text) => {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    area.style.pointerEvents = "none";
    document.body.appendChild(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    area.remove();
    return ok;
  };

  const copyText = async (text) => {
    if (navigator.clipboard && window.isSecureContext) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        return fallbackCopy(text);
      }
    }
    return fallbackCopy(text);
  };

  const activeCode = () => {
    if (!editor) return "";
    const panel = editor.querySelector(".tab-panel:not([hidden])");
    if (!panel) return "";
    const lines = $$(".code-line", panel);
    return lines.map((line) => line.textContent).join("\n");
  };

  $$(".copy-btn").forEach((button) => {
    button.addEventListener("click", async () => {
      let text = "";
      if (button.dataset.copy) text = button.dataset.copy;
      else if (button.dataset.copyTarget) {
        const target = document.getElementById(button.dataset.copyTarget);
        text = target ? target.textContent.trim() : "";
      } else if (button.hasAttribute("data-copy-code")) {
        text = activeCode();
      }
      if (!text) return;
      const ok = await copyText(text);
      if (!ok) {
        announce("Copy failed. Select the text and copy manually.");
        return;
      }
      const label = $(".copy-label", button);
      if (label) {
        if (!label.dataset.original) label.dataset.original = label.textContent;
        label.textContent = "Copied";
      }
      button.classList.add("is-copied");
      announce("Copied to clipboard");
      window.clearTimeout(button._copyTimer);
      button._copyTimer = window.setTimeout(() => {
        button.classList.remove("is-copied");
        if (label && label.dataset.original) label.textContent = label.dataset.original;
      }, 1600);
    });
  });

  /* ─── Current year ────────────────────────────────────────────────── */
  $$("[data-year]").forEach((el) => {
    el.textContent = String(new Date().getFullYear());
  });

  /* ─── Hero prism canvas: blue diagonal light ribbons ──────────────── */
  const canvas = $("#prism-canvas");
  if (canvas && canvas.getContext) {
    const ctx = canvas.getContext("2d");
    const heroBg = canvas.parentElement;
    let width = 0;
    let height = 0;
    let dpr = 1;
    let rafId = null;
    const pointer = { x: 0, y: 0, tx: 0, ty: 0 };

    const resizeCanvas = () => {
      const rect = heroBg.getBoundingClientRect();
      width = Math.max(1, rect.width);
      height = Math.max(1, rect.height);
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    };

    const drawBeam = (length, y, thickness, alpha, phase, time, coreShift) => {
      if (thickness <= 0 || alpha <= 0) return;
      const drift = Math.sin(time * 0.22 + phase) * thickness * 0.35;
      const breathe = 0.9 + Math.sin(time * 0.3 + phase * 1.7) * 0.1;
      const cy = y + drift;
      const th = thickness * breathe;

      // Layered soft edges built from a gradient whose opacity falls off
      // vertically, plus a few expanding translucent copies for glow.
      const step = coreShift * 0.01;
      const grad = ctx.createLinearGradient(-length / 2, 0, length / 2, 0);
      grad.addColorStop(0, "rgba(29, 78, 216, 0)");
      grad.addColorStop(Math.max(0.02, 0.14 + step), "rgba(29, 78, 216, 0)");
      grad.addColorStop(Math.min(0.46, 0.3 + step), `rgba(29, 78, 216, ${0.55 * alpha})`);
      grad.addColorStop(Math.min(0.53, 0.43 + step), `rgba(59, 130, 246, ${0.92 * alpha})`);
      grad.addColorStop(Math.min(0.58, 0.49 + step), `rgba(219, 234, 254, ${1 * alpha})`);
      grad.addColorStop(Math.min(0.63, 0.55 + step), `rgba(96, 165, 250, ${0.9 * alpha})`);
      grad.addColorStop(Math.min(0.78, 0.72 + step), `rgba(37, 99, 235, ${0.5 * alpha})`);
      grad.addColorStop(Math.max(0.82, 0.88 + step), "rgba(29, 78, 216, 0)");
      grad.addColorStop(1, "rgba(29, 78, 216, 0)");

      ctx.save();
      ctx.globalCompositeOperation = "lighter";

      // Wide diffuse halo layers.
      const halo = [
        [3.4, 0.055],
        [2.4, 0.08],
        [1.7, 0.11],
      ];
      halo.forEach(([scale, a]) => {
        ctx.fillStyle = grad;
        ctx.globalAlpha = a * alpha;
        ctx.fillRect(-length / 2, cy - (th * scale) / 2, length, th * scale);
      });

      // Main ribbon body.
      ctx.globalAlpha = 1;
      ctx.fillStyle = grad;
      ctx.fillRect(-length / 2, cy - th / 2, length, th);

      // Bright core seam.
      const coreGrad = ctx.createLinearGradient(-length / 2, 0, length / 2, 0);
      coreGrad.addColorStop(0, "rgba(191, 219, 254, 0)");
      coreGrad.addColorStop(Math.max(0.05, 0.26 + step), "rgba(147, 197, 253, 0)");
      coreGrad.addColorStop(Math.min(0.52, 0.46 + step), `rgba(191, 219, 254, ${0.55 * alpha})`);
      coreGrad.addColorStop(Math.min(0.55, 0.5 + step), `rgba(255, 255, 255, ${0.75 * alpha})`);
      coreGrad.addColorStop(Math.min(0.65, 0.6 + step), `rgba(147, 197, 253, ${0.4 * alpha})`);
      coreGrad.addColorStop(Math.min(0.8, 0.78 + step), "rgba(147, 197, 253, 0)");
      coreGrad.addColorStop(1, "rgba(147, 197, 253, 0)");
      ctx.fillStyle = coreGrad;
      ctx.globalAlpha = 1;
      const coreH = Math.max(1, th * 0.085);
      ctx.fillRect(-length / 2, cy - th * 0.28, length, coreH);
      ctx.globalAlpha = 0.75;
      ctx.fillRect(-length / 2, cy + th * 0.36, length, Math.max(1, th * 0.035));

      ctx.restore();
    };

    const drawScene = (time) => {
      ctx.clearRect(0, 0, width, height);

      // Soft central glow behind the headline.
      const glow = ctx.createRadialGradient(
        width * 0.5 + pointer.x * 18,
        height * 0.43 + pointer.y * 12,
        0,
        width * 0.5,
        height * 0.45,
        Math.max(width, height) * 0.62
      );
      glow.addColorStop(0, "rgba(37, 99, 235, 0.24)");
      glow.addColorStop(0.38, "rgba(29, 78, 216, 0.12)");
      glow.addColorStop(1, "rgba(3, 6, 13, 0)");
      ctx.fillStyle = glow;
      ctx.fillRect(0, 0, width, height);

      const isMobile = width < 720;
      const scale = isMobile ? 0.86 : 1;
      const length = Math.hypot(width, height) * 2.35;
      const h = height;
      const angle = -0.62 + pointer.x * 0.025;

      ctx.save();
      ctx.translate(width * 0.5 + pointer.x * 24, height * 0.46 + pointer.y * 16);
      ctx.rotate(angle);

      // Main beam positions are relative to the hero height so the
      // composition holds at every viewport.
      const beams = [
        { y: 0.01 * h, th: 0.24 * h * scale, a: 0.72, phase: 0.2, speed: 0.13, core: -3 },
        { y: -0.29 * h, th: 0.085 * h * scale, a: 0.42, phase: 2.1, speed: 0.22, core: 2 },
        { y: 0.3 * h, th: 0.075 * h * scale, a: 0.5, phase: 4.3, speed: 0.17, core: -2 },
        { y: -0.49 * h, th: 0.032 * h * scale, a: 0.42, phase: 1.2, speed: 0.29, core: 4 },
        { y: 0.49 * h, th: 0.04 * h * scale, a: 0.34, phase: 3.4, speed: 0.24, core: -4 },
        { y: -0.15 * h, th: 0.018 * h * scale, a: 0.35, phase: 5.2, speed: 0.34, core: 3 },
      ];

      beams.forEach((beam) => {
        const animated = reducedMotion.matches ? 0 : time;
        drawBeam(length, beam.y, beam.th, beam.a, beam.phase, animated * beam.speed + beam.phase, animated, beam.core);
      });

      ctx.restore();

      // Subtle edge darkening so the nav and scroll cue stay legible.
      const vignette = ctx.createLinearGradient(0, 0, 0, height);
      vignette.addColorStop(0, "rgba(3, 6, 13, 0.34)");
      vignette.addColorStop(0.22, "rgba(3, 6, 13, 0)");
      vignette.addColorStop(0.82, "rgba(3, 6, 13, 0)");
      vignette.addColorStop(1, "rgba(5, 7, 12, 0.78)");
      ctx.fillStyle = vignette;
      ctx.fillRect(0, 0, width, height);
    };

    const render = (now) => {
      pointer.x += (pointer.tx - pointer.x) * 0.045;
      pointer.y += (pointer.ty - pointer.y) * 0.045;
      drawScene(now / 1000);
      if (!reducedMotion.matches) rafId = requestAnimationFrame(render);
    };

    const start = () => {
      if (rafId) cancelAnimationFrame(rafId);
      rafId = null;
      pointer.x = pointer.tx;
      pointer.y = pointer.ty;
      if (reducedMotion.matches) {
        drawScene(0);
      } else {
        rafId = requestAnimationFrame(render);
      }
    };

    resizeCanvas();
    start();

    let resizeFrame = null;
    window.addEventListener(
      "resize",
      () => {
        if (resizeFrame) cancelAnimationFrame(resizeFrame);
        resizeFrame = requestAnimationFrame(() => {
          resizeCanvas();
          if (reducedMotion.matches) drawScene(0);
        });
      },
      { passive: true }
    );

    window.addEventListener(
      "pointermove",
      (event) => {
        if (reducedMotion.matches || event.pointerType === "touch") return;
        pointer.tx = (event.clientX / window.innerWidth - 0.5) * 2;
        pointer.ty = (event.clientY / window.innerHeight - 0.5) * 2;
      },
      { passive: true }
    );

    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        if (rafId) cancelAnimationFrame(rafId);
        rafId = null;
      } else if (!reducedMotion.matches && !rafId) {
        rafId = requestAnimationFrame(render);
      }
    });

    const onMotionChange = () => start();
    if (reducedMotion.addEventListener) reducedMotion.addEventListener("change", onMotionChange);
    else if (reducedMotion.addListener) reducedMotion.addListener(onMotionChange);
  }
})();

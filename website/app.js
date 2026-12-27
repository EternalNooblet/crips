/* crips.website - navigation, playground tabs, run replay, copy buttons,
   live hero field, scroll reveals and active-section navigation */
(() => {
  "use strict";

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const liveRegion = $("#live-region");
  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

  const announce = (message) => {
    if (!liveRegion) return;
    liveRegion.textContent = "";
    window.setTimeout(() => {
      liveRegion.textContent = message;
    }, 30);
  };

  /* ─── Scroll reveal ───────────────────────────────────────────────── */
  const revealEls = $$("[data-reveal]");
  const revealAll = () => revealEls.forEach((el) => el.classList.add("is-revealed"));

  if (reducedMotion.matches || !("IntersectionObserver" in window)) {
    revealAll();
  } else {
    const revealObserver = new IntersectionObserver(
      (entries, observer) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          entry.target.classList.add("is-revealed");
          observer.unobserve(entry.target);
        });
      },
      { threshold: 0.12, rootMargin: "0px 0px -6% 0px" }
    );
    revealEls.forEach((el) => revealObserver.observe(el));
    reducedMotion.addEventListener?.("change", (event) => {
      if (!event.matches) return;
      revealObserver.disconnect();
      revealAll();
    });
  }

  /* ─── Pause looping motion offscreen / in hidden tabs ─────────────── */
  const scopeEls = $$(".hero, .quickstart, .feature-row");
  if ("IntersectionObserver" in window) {
    const scopeObserver = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          entry.target.classList.toggle("is-inview", entry.isIntersecting);
        });
      },
      { threshold: 0 }
    );
    scopeEls.forEach((el) => scopeObserver.observe(el));
  } else {
    scopeEls.forEach((el) => el.classList.add("is-inview"));
  }

  /* ─── Header state + active-section navigation ────────────────────── */
  const header = $("#site-header");
  const navLinks = $$(".nav-link");
  const navTargets = navLinks
    .map((link) => {
      const href = link.getAttribute("href") || "";
      const id = href.startsWith("#") ? href.slice(1) : "";
      const el = id ? document.getElementById(id) : null;
      return el ? { link, el } : null;
    })
    .filter(Boolean);

  let headerTicking = false;
  const updateHeader = () => {
    if (!header) return;
    const maxScroll = document.documentElement.scrollHeight - window.innerHeight;
    const progress = maxScroll > 0 ? Math.min(1, Math.max(0, window.scrollY / maxScroll)) : 0;
    header.classList.toggle("is-scrolled", window.scrollY > 8);
    header.style.setProperty("--scroll-progress", progress.toFixed(4));
  };
  const requestHeaderUpdate = () => {
    if (headerTicking) return;
    headerTicking = true;
    window.requestAnimationFrame(() => {
      headerTicking = false;
      updateHeader();
    });
  };
  window.addEventListener("scroll", requestHeaderUpdate, { passive: true });
  window.addEventListener("resize", requestHeaderUpdate);
  updateHeader();

  const setActiveNav = (target) => {
    navLinks.forEach((link) => {
      const selected = Boolean(target && target.link === link);
      link.classList.toggle("is-active", selected);
      if (selected) link.setAttribute("aria-current", "location");
      else link.removeAttribute("aria-current");
    });
  };

  if (navTargets.length && "IntersectionObserver" in window) {
    const visibleTargets = new Set();
    const navObserver = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          const item = navTargets.find((candidate) => candidate.el === entry.target);
          if (!item) return;
          if (entry.isIntersecting) visibleTargets.add(item);
          else visibleTargets.delete(item);
        });
        let active = null;
        navTargets.forEach((item) => {
          if (visibleTargets.has(item)) active = item;
        });
        if (active) setActiveNav(active);
      },
      { rootMargin: "-34% 0px -65% 0px", threshold: 0 }
    );
    navTargets.forEach((item) => navObserver.observe(item.el));
  } else if (navTargets.length) {
    const updateActiveNav = () => {
      const marker = window.innerHeight * 0.34;
      let active = null;
      navTargets.forEach((item) => {
        const rect = item.el.getBoundingClientRect();
        if (rect.top <= marker && rect.bottom > marker) active = item;
      });
      if (active) setActiveNav(active);
    };
    window.addEventListener("scroll", updateActiveNav, { passive: true });
    window.addEventListener("resize", updateActiveNav);
    updateActiveNav();
  }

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
    document.addEventListener("click", (event) => {
      if (menuToggle.getAttribute("aria-expanded") !== "true") return;
      if (event.target.closest(".site-header")) return;
      setMenu(false);
    });
    window.addEventListener("resize", () => {
      if (window.innerWidth > 880) setMenu(false);
    });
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
    window.setTimeout(() => panel.classList.remove("is-replaying"), 1100);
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
        panel.scrollLeft = 0;
      }
    });
    if (focus) tab.focus();
    if (replay) {
      const activePanel = editor.querySelector(".tab-panel:not([hidden])");
      window.setTimeout(() => replayPanel(activePanel), 40);
    }
    window.requestAnimationFrame(updateScrollFades);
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
      editor.setAttribute("aria-busy", "true");
      if (status) status.classList.add("is-running");
      if (statusText) statusText.textContent = "running…";
      window.clearTimeout(runTimer);
      runTimer = window.setTimeout(() => {
        runButton.classList.remove("is-running");
        editor.classList.remove("is-running");
        editor.removeAttribute("aria-busy");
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

  /* ─── Overflow edge fades for scrolling code ──────────────────────── */
  const scrollFadeEls = $$(".code, .snippet-code");

  function updateScrollFade(el) {
    const maxScroll = el.scrollWidth - el.clientWidth;
    const scrollable = maxScroll > 2;
    el.classList.toggle("is-overflow-left", scrollable && el.scrollLeft > 2);
    el.classList.toggle("is-overflow-right", scrollable && el.scrollLeft < maxScroll - 2);
  }

  function updateScrollFades() {
    scrollFadeEls.forEach(updateScrollFade);
  }

  scrollFadeEls.forEach((el) => {
    el.addEventListener("scroll", () => updateScrollFade(el), { passive: true });
  });
  window.addEventListener("resize", updateScrollFades);
  window.addEventListener("load", updateScrollFades, { once: true });
  if (document.fonts?.ready) {
    document.fonts.ready.then(updateScrollFades).catch(() => {});
  }
  updateScrollFades();

  /* ─── Metrics pointer hairline ────────────────────────────────────── */
  const metricsGrid = $(".metrics-grid");
  if (metricsGrid) {
    metricsGrid.addEventListener(
      "pointermove",
      (event) => {
        const rect = metricsGrid.getBoundingClientRect();
        const x = Math.max(0, Math.min(rect.width, event.clientX - rect.left));
        metricsGrid.style.setProperty("--mx", `${x}px`);
      },
      { passive: true }
    );
  }

  /* ─── Hero live dithered field ────────────────────────────────────── */
  const initHeroField = () => {
    const hero = $(".hero");
    const canvas = $("[data-hero-field]");
    if (!hero || !canvas || !canvas.getContext) return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    const LEVEL_SIZES = [0, 2.3, 3.5, 4.8, 6.2];
    const LEVEL_COLORS = [
      null,
      "rgba(59, 130, 246, 0.34)",
      "rgba(59, 130, 246, 0.54)",
      "rgba(96, 165, 250, 0.74)",
      "rgba(138, 180, 255, 0.9)",
    ];

    let canvasW = 1;
    let canvasH = 1;
    let dpr = 1;
    let levels = new Uint8Array(0);
    let heroVisible = true;
    let rafId = 0;
    let lastDraw = 0;
    let time = 0;
    let copyRect = null;
    const pointer = { x: 0, y: 0, tx: 0, ty: 0, active: false };

    const defaultPointer = () => ({
      x: canvasW * (canvasW < 640 ? 0.5 : 0.62),
      y: canvasH * (canvasW < 640 ? 0.34 : 0.28),
    });

    const measureCopy = () => {
      const copy = $(".hero-copy");
      if (!copy) {
        copyRect = null;
        return;
      }
      const hr = hero.getBoundingClientRect();
      const cr = copy.getBoundingClientRect();
      copyRect = {
        left: cr.left - hr.left,
        top: cr.top - hr.top,
        right: cr.right - hr.left,
        bottom: cr.bottom - hr.top,
      };
    };

    const resize = () => {
      const rect = hero.getBoundingClientRect();
      const w = Math.max(1, Math.round(rect.width));
      const h = Math.max(1, Math.round(rect.height));
      const nextDpr = Math.min(window.devicePixelRatio || 1, 2);
      measureCopy();
      if (w === canvasW && h === canvasH && nextDpr === dpr && canvas.width) {
        render();
        return;
      }
      canvasW = w;
      canvasH = h;
      dpr = nextDpr;
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      if (!pointer.active) {
        const p = defaultPointer();
        pointer.x = pointer.tx = p.x;
        pointer.y = pointer.ty = p.y;
      }
      render();
    };

    const render = () => {
      if (!canvasW || !canvasH) return;
      ctx.clearRect(0, 0, canvasW, canvasH);

      const spacing = canvasW < 640 ? 12 : 15;
      const scale = spacing / 16;
      const cols = Math.ceil(canvasW / spacing) + 1;
      const rows = Math.ceil(canvasH / spacing) + 1;
      if (levels.length !== cols * rows) levels = new Uint8Array(cols * rows);

      const px = pointer.x;
      const py = pointer.y;
      const pointerRadius = Math.min(360, Math.max(150, canvasW * 0.26));
      const cr = copyRect;
      let idx = 0;

      for (let r = 0; r < rows; r++) {
        const y = r * spacing + spacing * 0.5;
        for (let c = 0; c < cols; c++, idx++) {
          const x = c * spacing + spacing * 0.5;
          const waveA = Math.sin(x * 0.014 + y * 0.021 + time * 0.9);
          const waveB = Math.sin(x * 0.011 - y * 0.016 - time * 0.55);
          const sweep = 0.5 + 0.5 * Math.sin((x + y * 0.6) * 0.01 - time * 0.7);
          let intensity = 0.24 + 0.1 * waveA + 0.07 * waveB + 0.13 * sweep * sweep * sweep;

          const dx = x - px;
          const dy = y - py;
          const d = Math.sqrt(dx * dx + dy * dy);
          if (d < pointerRadius) {
            const t = 1 - d / pointerRadius;
            intensity += t * t * 0.56 + 0.07 * t * Math.sin(d * 0.07 - time * 2.4);
          }

          if (cr) {
            const mx = Math.max(cr.left - x, 0, x - cr.right);
            const my = Math.max(cr.top - y, 0, y - cr.bottom);
            const md = Math.sqrt(mx * mx + my * my);
            if (md < 70) intensity *= 0.5 + 0.5 * (md / 70);
          }

          if (intensity < 0.06) {
            levels[idx] = 0;
            continue;
          }
          if (intensity > 0.96) intensity = 0.96;
          const threshold = BAYER[((r & 3) << 2) | (c & 3)] / 16;
          const q = Math.floor(intensity * 4 + threshold);
          levels[idx] = q > 4 ? 4 : q;
        }
      }

      for (let level = 1; level <= 4; level++) {
        ctx.fillStyle = LEVEL_COLORS[level];
        const size = LEVEL_SIZES[level] * scale;
        const half = size / 2;
        idx = 0;
        for (let r = 0; r < rows; r++) {
          const y = r * spacing + spacing * 0.5;
          for (let c = 0; c < cols; c++, idx++) {
            if (levels[idx] !== level) continue;
            const x = c * spacing + spacing * 0.5;
            ctx.fillRect(x - half, y - half, size, size);
          }
        }
      }
    };

    const stop = () => {
      if (!rafId) return;
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    };

    const loop = (ts) => {
      rafId = 0;
      if (!heroVisible || document.hidden || reducedMotion.matches) return;
      rafId = window.requestAnimationFrame(loop);
      if (ts - lastDraw < 32) return;
      const dt = Math.min(80, lastDraw ? ts - lastDraw : 16);
      lastDraw = ts;
      time += dt * 0.001;
      pointer.x += (pointer.tx - pointer.x) * 0.1;
      pointer.y += (pointer.ty - pointer.y) * 0.1;
      render();
    };

    const start = () => {
      if (rafId || !heroVisible || document.hidden || reducedMotion.matches) return;
      lastDraw = 0;
      rafId = window.requestAnimationFrame(loop);
    };

    const syncMotion = () => {
      stop();
      if (reducedMotion.matches) {
        time = 1.2;
        if (!pointer.active) {
          const p = defaultPointer();
          pointer.x = pointer.tx = p.x;
          pointer.y = pointer.ty = p.y;
        }
        render();
      } else {
        start();
      }
    };

    const onPointerMove = (event) => {
      if (reducedMotion.matches) return;
      const rect = hero.getBoundingClientRect();
      pointer.tx = event.clientX - rect.left;
      pointer.ty = event.clientY - rect.top;
      pointer.active = true;
    };
    const onPointerLeave = () => {
      if (reducedMotion.matches) return;
      pointer.active = false;
      const p = defaultPointer();
      pointer.tx = p.x;
      pointer.ty = p.y;
    };

    resize();
    reducedMotion.addEventListener?.("change", syncMotion);
    hero.addEventListener("pointermove", onPointerMove, { passive: true });
    hero.addEventListener("pointerleave", onPointerLeave, { passive: true });

    if ("ResizeObserver" in window) {
      const resizeObserver = new ResizeObserver(() => resize());
      resizeObserver.observe(hero);
    } else {
      window.addEventListener("resize", resize);
    }

    if ("IntersectionObserver" in window) {
      const heroObserver = new IntersectionObserver(
        (entries) => {
          entries.forEach((entry) => {
            heroVisible = entry.isIntersecting;
            if (!heroVisible) stop();
            else if (document.hidden) stop();
            else if (reducedMotion.matches) render();
            else start();
          });
        },
        { threshold: 0 }
      );
      heroObserver.observe(hero);
    }

    document.addEventListener("visibilitychange", () => {
      document.documentElement.classList.toggle("is-hidden-tab", document.hidden);
      if (document.hidden) stop();
      else if (!heroVisible) stop();
      else if (reducedMotion.matches) render();
      else start();
    });

    syncMotion();
  };

  try {
    initHeroField();
  } catch {
    /* Canvas field is decorative; the page remains fully usable. */
  }

  /* ─── Current year ────────────────────────────────────────────────── */
  $$("[data-year]").forEach((el) => {
    el.textContent = String(new Date().getFullYear());
  });
})();

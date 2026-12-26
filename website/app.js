/* crips.website - navigation, playground tabs, run replay, copy buttons */
(() => {
  "use strict";

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const liveRegion = $("#live-region");

  const announce = (message) => {
    if (!liveRegion) return;
    liveRegion.textContent = "";
    window.setTimeout(() => {
      liveRegion.textContent = message;
    }, 30);
  };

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
})();

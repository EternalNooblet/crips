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

  const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

  const hsvToRgb = (h, s, v) => {
    const hh = ((h % 1) + 1) % 1;
    const i = Math.floor(hh * 6);
    const f = hh * 6 - i;
    const p = v * (1 - s);
    const q = v * (1 - f * s);
    const t = v * (1 - (1 - f) * s);
    switch (i % 6) {
      case 0: return [v, t, p];
      case 1: return [q, v, p];
      case 2: return [p, v, t];
      case 3: return [p, q, v];
      case 4: return [t, p, v];
      default: return [v, p, q];
    }
  };

  /* ─── Shared WebGL helpers ────────────────────────────────────────── */
  const createShader = (gl, type, source) => {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      const info = gl.getShaderInfoLog(shader);
      gl.deleteShader(shader);
      throw new Error(info || "shader compile failed");
    }
    return shader;
  };

  const createGLProgram = (gl, vertexSource, fragmentSource) => {
    const vertexShader = createShader(gl, gl.VERTEX_SHADER, vertexSource);
    const fragmentShader = createShader(gl, gl.FRAGMENT_SHADER, fragmentSource);
    const program = gl.createProgram();
    gl.attachShader(program, vertexShader);
    gl.attachShader(program, fragmentShader);
    gl.linkProgram(program);
    gl.deleteShader(vertexShader);
    gl.deleteShader(fragmentShader);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      const info = gl.getProgramInfoLog(program);
      gl.deleteProgram(program);
      throw new Error(info || "program link failed");
    }
    const uniforms = {};
    const count = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS);
    for (let index = 0; index < count; index++) {
      const info = gl.getActiveUniform(program, index);
      if (!info) continue;
      const name = info.name.replace(/\[0\]$/, "");
      uniforms[name] = gl.getUniformLocation(program, name);
    }
    return { program, uniforms };
  };

  const createQuadBuffer = (gl) => {
    const buffer = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    return buffer;
  };

  const createRenderTarget = (gl, width, height) => {
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, width, height, 0, gl.RGBA, gl.HALF_FLOAT, null);
    const fbo = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
    const status = gl.checkFramebufferStatus(gl.FRAMEBUFFER);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    if (status !== gl.FRAMEBUFFER_COMPLETE) {
      gl.deleteFramebuffer(fbo);
      gl.deleteTexture(texture);
      throw new Error("Framebuffer incomplete");
    }
    return { texture, fbo, width, height, texelSizeX: 1 / width, texelSizeY: 1 / height };
  };

  const getGLSize = (base, aspect) => {
    if (aspect >= 1) {
      return { width: Math.max(2, Math.round(base * aspect)), height: Math.max(2, Math.round(base)) };
    }
    return { width: Math.max(2, Math.round(base)), height: Math.max(2, Math.round(base / Math.max(aspect, 0.2))) };
  };

  const bindTexture = (gl, texture, unit) => {
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, texture);
  };

  const observeVisibility = (section, onChange) => {
    let inView = false;
    const update = () => onChange(inView && !document.hidden);
    if ("IntersectionObserver" in window) {
      const observer = new IntersectionObserver(
        (entries) => {
          entries.forEach((entry) => {
            inView = entry.isIntersecting;
            update();
          });
        },
        { threshold: 0 }
      );
      observer.observe(section);
    } else {
      inView = true;
      update();
    }
    document.addEventListener("visibilitychange", update);
    return { refresh: update };
  };

  const GLSL_HEADER = "#version 300 es\nprecision highp float;\n";
  const GLSL_VERTEX = `${GLSL_HEADER}
layout(location = 0) in vec2 aPosition;
out vec2 vUv;
void main() {
  vUv = aPosition * 0.5 + 0.5;
  gl_Position = vec4(aPosition, 0.0, 1.0);
}`;

  /* ─── GSAP SplitText-style hero title ─────────────────────────────── */
  const initHeroTitle = () => {
    const title = $(".hero-title");
    if (!title || title.dataset.split === "true" || reducedMotion.matches) return;
    const lineSpans = $$(":scope > span", title);
    if (!lineSpans.length) return;

    const lines = lineSpans.map((lineEl) => {
      const chars = [];
      const walk = (node, inheritedClass) => {
        if (node.nodeType === Node.TEXT_NODE) {
          for (const ch of Array.from(node.textContent || "")) chars.push({ ch, cls: inheritedClass });
          return;
        }
        if (node.nodeType === Node.ELEMENT_NODE) {
          const cls = node.classList && node.classList.contains("hero-dot") ? "hero-dot" : inheritedClass;
          node.childNodes.forEach((child) => walk(child, cls));
        }
      };
      lineEl.childNodes.forEach((node) => walk(node, ""));
      return chars;
    });

    title.textContent = "";
    title.dataset.split = "true";
    let charIndex = 0;
    const charEls = [];
    lines.forEach((chars, lineIndex) => {
      const mask = document.createElement("span");
      mask.className = "title-line-mask";
      const line = document.createElement("span");
      line.className = "title-line";
      let word = null;
      const closeWord = () => {
        if (!word) return;
        line.appendChild(word);
        word = null;
      };
      chars.forEach((item) => {
        if (/\s/.test(item.ch)) {
          closeWord();
          line.appendChild(document.createTextNode(item.ch));
          return;
        }
        if (!word) {
          word = document.createElement("span");
          word.className = "title-word";
        }
        const charEl = document.createElement("span");
        charEl.className = "title-char" + (item.cls ? ` ${item.cls}` : "");
        charEl.textContent = item.ch;
        charEl.dataset.char = item.ch;
        charEl.style.setProperty("--char-i", String(charIndex++));
        charEls.push(charEl);
        word.appendChild(charEl);
      });
      closeWord();
      mask.appendChild(line);
      title.appendChild(mask);
      if (lineIndex < lines.length - 1) title.appendChild(document.createTextNode(" "));
    });

    title.classList.add("is-split", "is-animating");

    const scrambleGlyphs = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789<>/\\[]{}*+=-_#%&";
    window.requestAnimationFrame(() => {
      title.classList.remove("is-animating");
      title.classList.add("is-playing");
      const startTime = performance.now();
      const settleAt = charEls.map((_, index) => 420 + index * 26);
      let rafId = 0;
      title._scrambleRunning = true;
      const finalize = () => {
        window.cancelAnimationFrame(rafId);
        charEls.forEach((el) => {
          el.textContent = el.dataset.char;
        });
        title.classList.remove("is-playing", "is-animating");
        title.classList.add("is-ready");
        title._scrambleRunning = false;
      };
      const tick = (now) => {
        if (reducedMotion.matches) {
          finalize();
          return;
        }
        let done = true;
        const elapsed = now - startTime;
        charEls.forEach((el, index) => {
          if (elapsed < settleAt[index]) {
            done = false;
            el.textContent = scrambleGlyphs[Math.floor(Math.random() * scrambleGlyphs.length)];
          } else {
            el.textContent = el.dataset.char;
          }
        });
        if (done) finalize();
        else rafId = window.requestAnimationFrame(tick);
      };
      rafId = window.requestAnimationFrame(tick);
    });

    charEls.forEach((el) => {
      el.addEventListener("pointerenter", () => {
        if (reducedMotion.matches || title._scrambleRunning || el._hoverTimer) return;
        const original = el.dataset.char;
        if (!original || /\s/.test(original)) return;
        el.classList.add("is-scrambling");
        let frame = 0;
        el._hoverTimer = window.setInterval(() => {
          frame++;
          if (frame >= 6) {
            window.clearInterval(el._hoverTimer);
            el._hoverTimer = null;
            el.textContent = original;
            el.classList.remove("is-scrambling");
          } else {
            el.textContent = scrambleGlyphs[Math.floor(Math.random() * scrambleGlyphs.length)];
          }
        }, 45);
      });
    });
  };

  initHeroTitle();
  reducedMotion.addEventListener?.("change", (event) => {
    if (!event.matches) initHeroTitle();
  });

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

  let morphCleanup = null;

  const collectCodeTokens = (codeEl) => {
    if (!codeEl) return null;
    const codeStyle = getComputedStyle(codeEl);
    const tokens = [];
    $$(".code-line", codeEl).forEach((line) => {
      const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
      let node;
      while ((node = walker.nextNode())) {
        const text = node.textContent || "";
        if (!text.trim()) continue;
        const color = getComputedStyle(node.parentElement || line).color;
        const regex = /\S+/g;
        let match;
        while ((match = regex.exec(text))) {
          const range = document.createRange();
          range.setStart(node, match.index);
          range.setEnd(node, match.index + match[0].length);
          const rect = range.getBoundingClientRect();
          if (rect.width <= 0 || rect.height <= 0) continue;
          tokens.push({ text: match[0], color, rect });
        }
      }
    });
    return {
      tokens,
      font: {
        fontFamily: codeStyle.fontFamily,
        fontSize: codeStyle.fontSize,
        fontWeight: codeStyle.fontWeight,
        fontStyle: codeStyle.fontStyle,
        letterSpacing: codeStyle.letterSpacing,
      },
    };
  };

  const createCodeMorph = (newPanel, oldInfo, oldEditorHeight) => {
    if (!editor || !newPanel || !oldInfo || !oldInfo.tokens.length) return;
    const newCodeEl = newPanel.querySelector(".code");
    if (!newCodeEl) return;
    editor.classList.add("is-morphing");
    const newEditorHeight = editor.getBoundingClientRect().height;
    if (oldEditorHeight > newEditorHeight + 1) editor.style.minHeight = `${oldEditorHeight}px`;
    const newInfo = collectCodeTokens(newCodeEl);
    if (!newInfo || !newInfo.tokens.length) {
      editor.classList.remove("is-morphing");
      editor.style.minHeight = "";
      return;
    }

    const editorRect = editor.getBoundingClientRect();
    const originX = editorRect.left + editor.clientLeft;
    const originY = editorRect.top + editor.clientTop;
    const overlay = document.createElement("div");
    overlay.className = "code-morph";
    overlay.setAttribute("aria-hidden", "true");

    const styleToken = (el, font, color) => {
      el.style.fontFamily = font.fontFamily;
      el.style.fontSize = font.fontSize;
      el.style.fontWeight = font.fontWeight;
      el.style.fontStyle = font.fontStyle;
      el.style.letterSpacing = font.letterSpacing;
      el.style.color = color;
    };

    const usedNew = new Set();
    const oldMatched = new Map();
    oldInfo.tokens.forEach((oldTok, oldIndex) => {
      let bestIndex = -1;
      let bestScore = Infinity;
      for (let newIndex = 0; newIndex < newInfo.tokens.length; newIndex++) {
        if (usedNew.has(newIndex)) continue;
        const newTok = newInfo.tokens[newIndex];
        if (newTok.text !== oldTok.text) continue;
        const distance = Math.hypot(newTok.rect.left - oldTok.rect.left, newTok.rect.top - oldTok.rect.top);
        const score = distance + (newTok.color === oldTok.color ? 0 : 160);
        if (score < bestScore) {
          bestScore = score;
          bestIndex = newIndex;
        }
      }
      if (bestIndex >= 0) {
        usedNew.add(bestIndex);
        oldMatched.set(oldIndex, bestIndex);
      }
    });

    const animations = [];
    const addToken = (text, rect, font, color) => {
      const span = document.createElement("span");
      span.className = "code-morph-token";
      span.textContent = text;
      styleToken(span, font, color);
      span.style.left = `${rect.left - originX}px`;
      span.style.top = `${rect.top - originY}px`;
      overlay.appendChild(span);
      return span;
    };

    oldInfo.tokens.forEach((oldTok, index) => {
      const span = addToken(oldTok.text, oldTok.rect, oldInfo.font, oldTok.color);
      const matchedIndex = oldMatched.get(index);
      if (matchedIndex !== undefined) {
        const newTok = newInfo.tokens[matchedIndex];
        const dx = newTok.rect.left - oldTok.rect.left;
        const dy = newTok.rect.top - oldTok.rect.top;
        animations.push(
          span.animate(
            [
              { transform: "translate(0px, 0px)", color: oldTok.color, opacity: 1 },
              { transform: `translate(${dx}px, ${dy}px)`, color: newTok.color, opacity: 1 },
            ],
            {
              duration: 520,
              delay: Math.min(140, index * 3),
              easing: "cubic-bezier(0.22, 1, 0.36, 1)",
              fill: "both",
            }
          )
        );
      } else {
        animations.push(
          span.animate(
            [
              { transform: "translate(0px, 0px) scale(1)", opacity: 1 },
              { transform: "translate(0px, -8px) scale(0.96)", opacity: 0 },
            ],
            {
              duration: 240,
              delay: Math.min(70, index * 2),
              easing: "cubic-bezier(0.22, 1, 0.36, 1)",
              fill: "both",
            }
          )
        );
      }
    });

    newInfo.tokens.forEach((newTok, index) => {
      if (usedNew.has(index)) return;
      const span = addToken(newTok.text, newTok.rect, newInfo.font, newTok.color);
      animations.push(
        span.animate(
          [
            { transform: "translate(0px, 10px) scale(0.96)", opacity: 0 },
            { transform: "translate(0px, 0px) scale(1)", opacity: 1 },
          ],
          {
            duration: 320,
            delay: 160 + Math.min(120, index * 3),
            easing: "cubic-bezier(0.22, 1, 0.36, 1)",
            fill: "both",
          }
        )
      );
    });

    editor.appendChild(overlay);

    let finished = false;
    const cleanup = () => {
      if (finished) return;
      finished = true;
      window.clearTimeout(timer);
      animations.forEach((animation) => {
        try {
          animation.cancel();
        } catch {}
      });
      overlay.remove();
      editor.classList.remove("is-morphing");
      editor.style.minHeight = "";
      if (morphCleanup === cleanup) morphCleanup = null;
    };
    const timer = window.setTimeout(cleanup, 760);
    morphCleanup = cleanup;
  };

  const activateTab = (tab, { focus = false, replay = true } = {}) => {
    if (!tab || !editor) return;
    if (morphCleanup) morphCleanup();
    const oldPanel = editor.querySelector(".tab-panel:not([hidden])");
    const panelId = tab.getAttribute("aria-controls");
    const newPanel = panels.find((panel) => panel.id === panelId) || null;
    const shouldMorph = Boolean(oldPanel && newPanel && oldPanel !== newPanel && !reducedMotion.matches);
    let oldInfo = null;
    let oldEditorHeight = 0;
    if (shouldMorph) {
      oldInfo = collectCodeTokens(oldPanel.querySelector(".code"));
      oldEditorHeight = editor.getBoundingClientRect().height;
    }

    tabs.forEach((item) => {
      const selected = item === tab;
      item.classList.toggle("is-active", selected);
      item.setAttribute("aria-selected", String(selected));
      item.tabIndex = selected ? 0 : -1;
    });
    panels.forEach((panel) => {
      const selected = panel.id === panelId;
      panel.hidden = !selected;
      if (selected) {
        const codeEl = panel.querySelector(".code");
        if (codeEl) codeEl.scrollLeft = 0;
        if (replay) {
          panel.classList.remove("is-replaying");
          void panel.offsetWidth;
          panel.scrollLeft = 0;
        }
      }
    });
    if (focus) tab.focus();
    if (shouldMorph) createCodeMorph(newPanel, oldInfo, oldEditorHeight);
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

  /* ─── Hero fallback dither field ──────────────────────────────────── */
  const initHeroDither = (canvas) => {
    const hero = $(".hero");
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

  document.addEventListener("visibilitychange", () => {
    document.documentElement.classList.toggle("is-hidden-tab", document.hidden);
  });

  /* ─── Hero WebGL fluid ink field ──────────────────────────────────── */
  const initHeroFluid = () => {
    const hero = $(".hero");
    const canvas = $("[data-hero-field]");
    if (!hero || !canvas) return false;
    let gl = null;
    try {
      gl = canvas.getContext("webgl2", {
        alpha: false,
        antialias: false,
        depth: false,
        stencil: false,
        powerPreference: "high-performance",
      });
    } catch {}
    if (!gl) return false;
    if (!gl.getExtension("EXT_color_buffer_float")) return false;

    try {
      createQuadBuffer(gl);
      gl.disable(gl.BLEND);
      gl.disable(gl.DEPTH_TEST);
      gl.disable(gl.CULL_FACE);

      const splatProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uTarget;
uniform float uAspect;
uniform vec3 uColor;
uniform vec2 uPoint;
uniform float uRadius;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec2 p = vUv - uPoint;
  p.x *= uAspect;
  vec3 splat = exp(-dot(p, p) / uRadius) * uColor;
  vec3 base = texture(uTarget, vUv).xyz;
  fragColor = vec4(base + splat, 1.0);
}`);
      const advectionProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uVelocity;
uniform sampler2D uSource;
uniform vec2 uTexelSize;
uniform float uDt;
uniform float uDissipation;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec2 coord = vUv - uDt * texture(uVelocity, vUv).xy * uTexelSize;
  fragColor = vec4(texture(uSource, coord).rgb / (1.0 + uDissipation * uDt), 1.0);
}`);
      const divergenceProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uVelocity;
uniform vec2 uTexelSize;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec2 L = texture(uVelocity, vUv - vec2(uTexelSize.x, 0.0)).xy;
  vec2 R = texture(uVelocity, vUv + vec2(uTexelSize.x, 0.0)).xy;
  vec2 T = texture(uVelocity, vUv + vec2(0.0, uTexelSize.y)).xy;
  vec2 B = texture(uVelocity, vUv - vec2(0.0, uTexelSize.y)).xy;
  float div = 0.5 * (R.x - L.x + T.y - B.y);
  fragColor = vec4(div, 0.0, 0.0, 1.0);
}`);
      const curlProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uVelocity;
uniform vec2 uTexelSize;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec2 L = texture(uVelocity, vUv - vec2(uTexelSize.x, 0.0)).xy;
  vec2 R = texture(uVelocity, vUv + vec2(uTexelSize.x, 0.0)).xy;
  vec2 T = texture(uVelocity, vUv + vec2(0.0, uTexelSize.y)).xy;
  vec2 B = texture(uVelocity, vUv - vec2(0.0, uTexelSize.y)).xy;
  float vorticity = R.y - L.y - T.x + B.x;
  fragColor = vec4(0.5 * vorticity, 0.0, 0.0, 1.0);
}`);
      const vorticityProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uVelocity;
uniform sampler2D uCurl;
uniform vec2 uTexelSize;
uniform float uCurlStrength;
uniform float uDt;
in vec2 vUv;
out vec4 fragColor;
void main() {
  float L = texture(uCurl, vUv - vec2(uTexelSize.x, 0.0)).x;
  float R = texture(uCurl, vUv + vec2(uTexelSize.x, 0.0)).x;
  float T = texture(uCurl, vUv + vec2(0.0, uTexelSize.y)).x;
  float B = texture(uCurl, vUv - vec2(0.0, uTexelSize.y)).x;
  float C = texture(uCurl, vUv).x;
  vec2 force = 0.5 * vec2(abs(T) - abs(B), abs(R) - abs(L));
  force /= length(force) + 0.0001;
  force *= uCurlStrength * C;
  force.y *= -1.0;
  vec2 velocity = texture(uVelocity, vUv).xy;
  velocity += force * uDt;
  velocity = clamp(velocity, vec2(-1000.0), vec2(1000.0));
  fragColor = vec4(velocity, 0.0, 1.0);
}`);
      const pressureProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uPressure;
uniform sampler2D uDivergence;
uniform vec2 uTexelSize;
in vec2 vUv;
out vec4 fragColor;
void main() {
  float L = texture(uPressure, vUv - vec2(uTexelSize.x, 0.0)).x;
  float R = texture(uPressure, vUv + vec2(uTexelSize.x, 0.0)).x;
  float T = texture(uPressure, vUv + vec2(0.0, uTexelSize.y)).x;
  float B = texture(uPressure, vUv - vec2(0.0, uTexelSize.y)).x;
  float divergence = texture(uDivergence, vUv).x;
  float pressure = (L + R + B + T - divergence) * 0.25;
  fragColor = vec4(pressure, 0.0, 0.0, 1.0);
}`);
      const gradientProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uPressure;
uniform sampler2D uVelocity;
uniform vec2 uTexelSize;
in vec2 vUv;
out vec4 fragColor;
void main() {
  float L = texture(uPressure, vUv - vec2(uTexelSize.x, 0.0)).x;
  float R = texture(uPressure, vUv + vec2(uTexelSize.x, 0.0)).x;
  float T = texture(uPressure, vUv + vec2(0.0, uTexelSize.y)).x;
  float B = texture(uPressure, vUv - vec2(0.0, uTexelSize.y)).x;
  vec2 velocity = texture(uVelocity, vUv).xy;
  velocity -= vec2(R - L, T - B);
  fragColor = vec4(velocity, 0.0, 1.0);
}`);
      const displayProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uTexture;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec3 ink = texture(uTexture, vUv).rgb;
  ink = max(ink, 0.0);
  ink = ink / (1.0 + ink * 0.24);
  vec3 bg = vec3(0.0196, 0.0275, 0.0471);
  fragColor = vec4(bg + ink, 1.0);
}`);

      const vel = { read: null, write: null };
      const dye = { read: null, write: null };
      const pressure = { read: null, write: null };
      let divergence = null;
      let curl = null;
      let aspect = 1;
      let simTexelX = 0.01;
      let simTexelY = 0.01;

      const swap = (pair) => {
        const temp = pair.read;
        pair.read = pair.write;
        pair.write = temp;
      };
      const destroyTarget = (target) => {
        if (!target) return;
        if (target.fbo) gl.deleteFramebuffer(target.fbo);
        if (target.texture) gl.deleteTexture(target.texture);
      };
      const clearTarget = (target) => {
        if (!target) return;
        gl.bindFramebuffer(gl.FRAMEBUFFER, target.fbo);
        gl.viewport(0, 0, target.width, target.height);
        gl.clearColor(0, 0, 0, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
      };
      const allocate = () => {
        [vel.read, vel.write, dye.read, dye.write, divergence, curl, pressure.read, pressure.write].forEach(destroyTarget);
        const w = canvas.width;
        const h = canvas.height;
        aspect = w / Math.max(1, h);
        const simSize = getGLSize(140, aspect);
        const dyeSize = getGLSize(340, aspect);
        vel.read = createRenderTarget(gl, simSize.width, simSize.height);
        vel.write = createRenderTarget(gl, simSize.width, simSize.height);
        dye.read = createRenderTarget(gl, dyeSize.width, dyeSize.height);
        dye.write = createRenderTarget(gl, dyeSize.width, dyeSize.height);
        divergence = createRenderTarget(gl, simSize.width, simSize.height);
        curl = createRenderTarget(gl, simSize.width, simSize.height);
        pressure.read = createRenderTarget(gl, simSize.width, simSize.height);
        pressure.write = createRenderTarget(gl, simSize.width, simSize.height);
        simTexelX = vel.read.texelSizeX;
        simTexelY = vel.read.texelSizeY;
        [vel.read, vel.write, dye.read, dye.write, divergence, curl, pressure.read, pressure.write].forEach(clearTarget);
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      };

      const runProgram = (programObj, target, configure) => {
        gl.bindFramebuffer(gl.FRAMEBUFFER, target ? target.fbo : null);
        gl.viewport(0, 0, target ? target.width : canvas.width, target ? target.height : canvas.height);
        gl.useProgram(programObj.program);
        configure(programObj.uniforms);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      };

      const pickFluidColor = () => {
        const r = Math.random();
        let hue;
        if (r < 0.62) hue = 0.55 + Math.random() * 0.11;
        else if (r < 0.78) hue = 0.47 + Math.random() * 0.08;
        else if (r < 0.88) hue = 0.65 + Math.random() * 0.08;
        else if (r < 0.94) hue = 0.72 + Math.random() * 0.08;
        else if (r < 0.98) hue = 0.86 + Math.random() * 0.1;
        else hue = Math.random() < 0.5 ? 0.06 + Math.random() * 0.06 : 0.94 + Math.random() * 0.05;
        const rgb = hsvToRgb(hue, 0.76 + Math.random() * 0.24, 0.8 + Math.random() * 0.2);
        const scale = 0.62 + Math.random() * 0.34;
        return [rgb[0] * scale, rgb[1] * scale, rgb[2] * scale];
      };

      const applySplat = (x, y, dx, dy, color, radius) => {
        runProgram(splatProgram, vel.write, (u) => {
          bindTexture(gl, vel.read.texture, 0);
          gl.uniform1i(u.uTarget, 0);
          gl.uniform1f(u.uAspect, aspect);
          gl.uniform3f(u.uColor, dx, dy, 0);
          gl.uniform2f(u.uPoint, x, y);
          gl.uniform1f(u.uRadius, radius);
        });
        swap(vel);
        runProgram(splatProgram, dye.write, (u) => {
          bindTexture(gl, dye.read.texture, 0);
          gl.uniform1i(u.uTarget, 0);
          gl.uniform1f(u.uAspect, aspect);
          gl.uniform3f(u.uColor, color[0], color[1], color[2]);
          gl.uniform2f(u.uPoint, x, y);
          gl.uniform1f(u.uRadius, radius);
        });
        swap(dye);
      };

      const step = (dt) => {
        runProgram(curlProgram, curl, (u) => {
          bindTexture(gl, vel.read.texture, 0);
          gl.uniform1i(u.uVelocity, 0);
          gl.uniform2f(u.uTexelSize, simTexelX, simTexelY);
        });
        runProgram(vorticityProgram, vel.write, (u) => {
          bindTexture(gl, vel.read.texture, 0);
          bindTexture(gl, curl.texture, 1);
          gl.uniform1i(u.uVelocity, 0);
          gl.uniform1i(u.uCurl, 1);
          gl.uniform2f(u.uTexelSize, simTexelX, simTexelY);
          gl.uniform1f(u.uCurlStrength, 24);
          gl.uniform1f(u.uDt, dt);
        });
        swap(vel);
        runProgram(divergenceProgram, divergence, (u) => {
          bindTexture(gl, vel.read.texture, 0);
          gl.uniform1i(u.uVelocity, 0);
          gl.uniform2f(u.uTexelSize, simTexelX, simTexelY);
        });
        clearTarget(pressure.write);
        swap(pressure);
        for (let i = 0; i < 14; i++) {
          runProgram(pressureProgram, pressure.write, (u) => {
            bindTexture(gl, pressure.read.texture, 0);
            bindTexture(gl, divergence.texture, 1);
            gl.uniform1i(u.uPressure, 0);
            gl.uniform1i(u.uDivergence, 1);
            gl.uniform2f(u.uTexelSize, simTexelX, simTexelY);
          });
          swap(pressure);
        }
        runProgram(gradientProgram, vel.write, (u) => {
          bindTexture(gl, pressure.read.texture, 0);
          bindTexture(gl, vel.read.texture, 1);
          gl.uniform1i(u.uPressure, 0);
          gl.uniform1i(u.uVelocity, 1);
          gl.uniform2f(u.uTexelSize, simTexelX, simTexelY);
        });
        swap(vel);
        runProgram(advectionProgram, vel.write, (u) => {
          bindTexture(gl, vel.read.texture, 0);
          bindTexture(gl, vel.read.texture, 1);
          gl.uniform1i(u.uVelocity, 0);
          gl.uniform1i(u.uSource, 1);
          gl.uniform2f(u.uTexelSize, simTexelX, simTexelY);
          gl.uniform1f(u.uDt, dt);
          gl.uniform1f(u.uDissipation, 0.22);
        });
        swap(vel);
        runProgram(advectionProgram, dye.write, (u) => {
          bindTexture(gl, vel.read.texture, 0);
          bindTexture(gl, dye.read.texture, 1);
          gl.uniform1i(u.uVelocity, 0);
          gl.uniform1i(u.uSource, 1);
          gl.uniform2f(u.uTexelSize, simTexelX, simTexelY);
          gl.uniform1f(u.uDt, dt);
          gl.uniform1f(u.uDissipation, 0.68);
        });
        swap(dye);
      };

      let simTime = 0;
      const render = () => {
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.useProgram(displayProgram.program);
        bindTexture(gl, dye.read.texture, 0);
        gl.uniform1i(displayProgram.uniforms.uTexture, 0);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      };

      let rafId = 0;
      let lastTs = 0;
      let active = true;
      let nextAutoSplat = 0;
      const pendingSplats = [];
      const pointer = { x: 0, y: 0, px: 0, py: 0, active: false, moved: false, color: pickFluidColor(), colorTime: 0 };

      const seed = () => {
        for (let i = 0; i < 10; i++) {
          const x = 0.08 + Math.random() * 0.84;
          const y = 0.12 + Math.random() * 0.76;
          const angle = Math.random() * Math.PI * 2;
          const speed = 180 + Math.random() * 400;
          applySplat(x, y, Math.cos(angle) * speed, Math.sin(angle) * speed, pickFluidColor(), 0.004 + Math.random() * 0.006);
        }
        for (let i = 0; i < 18; i++) step(1 / 60);
      };

      const resize = () => {
        const rect = hero.getBoundingClientRect();
        const w = Math.max(1, Math.round(rect.width));
        const h = Math.max(1, Math.round(rect.height));
        const dpr = Math.min(window.devicePixelRatio || 1, 1.25);
        const bw = Math.max(2, Math.round(w * dpr));
        const bh = Math.max(2, Math.round(h * dpr));
        if (canvas.width === bw && canvas.height === bh && vel.read) return;
        canvas.width = bw;
        canvas.height = bh;
        allocate();
        seed();
        render();
      };

      const stop = () => {
        if (!rafId) return;
        window.cancelAnimationFrame(rafId);
        rafId = 0;
      };

      const loop = (ts) => {
        rafId = 0;
        if (!active || reducedMotion.matches) return;
        rafId = window.requestAnimationFrame(loop);
        if (ts - lastTs < 32) return;
        const dt = clamp((ts - lastTs) / 1000, 0.008, 0.033);
        lastTs = ts;
        simTime += dt;

        if (pointer.active && pointer.moved) {
          const dx = (pointer.x - pointer.px) * 6000;
          const dy = (pointer.y - pointer.py) * 6000;
          applySplat(pointer.x, pointer.y, dx, dy, pointer.color.map((c) => c * 0.62), 0.0015);
          pointer.px = pointer.x;
          pointer.py = pointer.y;
          pointer.moved = false;
        }
        if (pointer.active && ts - pointer.colorTime > 850) {
          pointer.color = pickFluidColor();
          pointer.colorTime = ts;
        }
        while (pendingSplats.length) {
          const splat = pendingSplats.shift();
          applySplat(splat.x, splat.y, splat.dx, splat.dy, splat.color, splat.radius);
        }
        if (ts > nextAutoSplat) {
          nextAutoSplat = ts + 1400 + Math.random() * 1600;
          const x = 0.06 + Math.random() * 0.88;
          const y = Math.random();
          const angle = Math.random() * Math.PI * 2;
          const speed = 200 + Math.random() * 320;
          applySplat(x, y, Math.cos(angle) * speed, Math.sin(angle) * speed, pickFluidColor().map((c) => c * 1.05), 0.0045 + Math.random() * 0.0045);
        }
        step(Math.min(dt, 0.016));
        render();
      };

      const start = () => {
        if (rafId || !active || reducedMotion.matches || document.hidden) return;
        lastTs = 0;
        rafId = window.requestAnimationFrame(loop);
      };

      const onPointerMove = (event) => {
        if (reducedMotion.matches) return;
        const rect = hero.getBoundingClientRect();
        const x = clamp((event.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
        const y = clamp(1 - (event.clientY - rect.top) / Math.max(1, rect.height), 0, 1);
        if (!pointer.active) {
          pointer.px = x;
          pointer.py = y;
          pointer.color = pickFluidColor();
          pointer.colorTime = performance.now();
        }
        pointer.x = x;
        pointer.y = y;
        pointer.active = true;
        pointer.moved = true;
      };
      const onPointerLeave = () => {
        pointer.active = false;
        pointer.moved = false;
      };
      const onPointerDown = (event) => {
        if (reducedMotion.matches) return;
        const rect = hero.getBoundingClientRect();
        const x = clamp((event.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
        const y = clamp(1 - (event.clientY - rect.top) / Math.max(1, rect.height), 0, 1);
        for (let i = 0; i < 5; i++) {
          const angle = (i / 5) * Math.PI * 2 + Math.random() * 0.6;
          const speed = 260 + Math.random() * 360;
          pendingSplats.push({
            x,
            y,
            dx: Math.cos(angle) * speed,
            dy: Math.sin(angle) * speed,
            color: pickFluidColor(),
            radius: 0.0024 + Math.random() * 0.0024,
          });
        }
      };

      resize();
      hero.addEventListener("pointermove", onPointerMove, { passive: true });
      hero.addEventListener("pointerleave", onPointerLeave, { passive: true });
      hero.addEventListener("pointerdown", onPointerDown, { passive: true });
      observeVisibility(hero, (visible) => {
        active = visible;
        if (!visible) stop();
        else if (reducedMotion.matches) render();
        else start();
      });
      if ("ResizeObserver" in window) {
        const observer = new ResizeObserver(() => {
          resize();
          if (reducedMotion.matches || !active) render();
        });
        observer.observe(hero);
      } else {
        window.addEventListener("resize", resize);
      }
      reducedMotion.addEventListener?.("change", () => {
        stop();
        if (reducedMotion.matches) {
          resize();
          render();
        } else if (active) start();
      });
      nextAutoSplat = performance.now() + 1000;
      return true;
    } catch {
      return false;
    }
  };

  /* ─── Quickstart iridescent feedback puddle ───────────────────────── */
  const initPuddleField = () => {
    const section = $(".quickstart");
    const canvas = $("[data-puddle-field]");
    if (!section || !canvas) return;
    let gl = null;
    try {
      gl = canvas.getContext("webgl2", {
        alpha: false,
        antialias: false,
        depth: false,
        stencil: false,
        powerPreference: "high-performance",
      });
    } catch {}
    if (!gl || !gl.getExtension("EXT_color_buffer_float")) return;

    try {
      createQuadBuffer(gl);
      gl.disable(gl.BLEND);
      gl.disable(gl.DEPTH_TEST);
      gl.disable(gl.CULL_FACE);

      const feedbackProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uPrev;
uniform float uTime;
uniform vec2 uPointer;
uniform float uPointerStrength;
uniform float uAspect;
uniform vec2 uTexel;
uniform vec2 uSplatPosA;
uniform vec3 uSplatColorA;
uniform float uSplatRadiusA;
uniform vec2 uSplatPosB;
uniform vec3 uSplatColorB;
uniform float uSplatRadiusB;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec2 uv = vUv;
  vec2 d = uv - uPointer;
  d.x *= uAspect;
  float dist = length(d);
  float influence = exp(-dist * dist / 0.035) * uPointerStrength;
  float angle = influence * 1.8;
  mat2 rot = mat2(cos(angle), -sin(angle), sin(angle), cos(angle));
  vec2 rel = uv - uPointer;
  rel.x *= uAspect;
  rel = rot * rel;
  vec2 warped = uPointer + vec2(rel.x / uAspect, rel.y);
  vec2 flow = vec2(sin(uv.y * 7.0 + uTime * 0.55), cos(uv.x * 6.0 - uTime * 0.45));
  warped += flow * (0.0018 + influence * 0.004);
  warped = (warped - 0.5) * 0.997 + 0.5;
  warped = clamp(warped, 0.001, 0.999);
  vec3 prev = texture(uPrev, warped).rgb;
  vec3 smear = (
    texture(uPrev, warped + vec2(uTexel.x * 2.0, 0.0)).rgb +
    texture(uPrev, warped - vec2(uTexel.x * 2.0, 0.0)).rgb +
    texture(uPrev, warped + vec2(0.0, uTexel.y * 2.0)).rgb +
    texture(uPrev, warped - vec2(0.0, uTexel.y * 2.0)).rgb
  ) * 0.25;
  vec3 col = mix(prev, smear, 0.3);
  col *= 0.986;
  if (uSplatRadiusA > 0.0) {
    vec2 sd = uv - uSplatPosA;
    sd.x *= uAspect;
    col += uSplatColorA * exp(-dot(sd, sd) / uSplatRadiusA);
  }
  if (uSplatRadiusB > 0.0) {
    vec2 sd = uv - uSplatPosB;
    sd.x *= uAspect;
    col += uSplatColorB * exp(-dot(sd, sd) / uSplatRadiusB);
  }
  fragColor = vec4(clamp(col, 0.0, 4.0), 1.0);
}`);
      const displayProgram = createGLProgram(gl, GLSL_VERTEX, `${GLSL_HEADER}
uniform sampler2D uTexture;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec3 col = texture(uTexture, vUv).rgb;
  col = max(col, 0.0);
  col = col / (1.0 + col * 0.4);
  vec3 bg = vec3(0.0275, 0.0431, 0.0706);
  fragColor = vec4(bg + col * 0.98, 1.0);
}`);

      const targetA = { read: null, write: null };
      const swap = () => {
        const temp = targetA.read;
        targetA.read = targetA.write;
        targetA.write = temp;
      };
      let aspect = 1;
      let texelX = 0.01;
      let texelY = 0.01;
      let simTime = 0;

      const clearTarget = (target) => {
        gl.bindFramebuffer(gl.FRAMEBUFFER, target.fbo);
        gl.viewport(0, 0, target.width, target.height);
        gl.clearColor(0, 0, 0, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
      };
      const destroyTarget = (target) => {
        if (!target) return;
        if (target.fbo) gl.deleteFramebuffer(target.fbo);
        if (target.texture) gl.deleteTexture(target.texture);
      };
      const allocate = () => {
        destroyTarget(targetA.read);
        destroyTarget(targetA.write);
        const w = canvas.width;
        const h = canvas.height;
        aspect = w / Math.max(1, h);
        const size = getGLSize(300, aspect);
        targetA.read = createRenderTarget(gl, size.width, size.height);
        targetA.write = createRenderTarget(gl, size.width, size.height);
        texelX = targetA.read.texelSizeX;
        texelY = targetA.read.texelSizeY;
        clearTarget(targetA.read);
        clearTarget(targetA.write);
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      };

      const pickPuddleColor = () => {
        const palette = [
          0.58 + Math.random() * 0.05,
          0.5 + Math.random() * 0.05,
          0.74 + Math.random() * 0.07,
          0.86 + Math.random() * 0.08,
          0.33 + Math.random() * 0.05,
          0.07 + Math.random() * 0.05,
        ];
        const hue = palette[Math.floor(Math.random() * palette.length)];
        const rgb = hsvToRgb(hue, 0.85 + Math.random() * 0.15, 0.88 + Math.random() * 0.12);
        const scale = 0.64 + Math.random() * 0.32;
        return [rgb[0] * scale, rgb[1] * scale, rgb[2] * scale];
      };

      const runFeedback = ({ pointerX = 0.5, pointerY = 0.5, pointerStrength = 0, splatA = null, splatB = null, dt = 1 / 60 }) => {
        simTime += dt;
        gl.bindFramebuffer(gl.FRAMEBUFFER, targetA.write.fbo);
        gl.viewport(0, 0, targetA.write.width, targetA.write.height);
        gl.useProgram(feedbackProgram.program);
        const u = feedbackProgram.uniforms;
        bindTexture(gl, targetA.read.texture, 0);
        gl.uniform1i(u.uPrev, 0);
        gl.uniform1f(u.uTime, simTime);
        gl.uniform2f(u.uPointer, pointerX, pointerY);
        gl.uniform1f(u.uPointerStrength, pointerStrength);
        gl.uniform1f(u.uAspect, aspect);
        gl.uniform2f(u.uTexel, texelX, texelY);
        if (splatA) {
          gl.uniform2f(u.uSplatPosA, splatA.x, splatA.y);
          gl.uniform3f(u.uSplatColorA, splatA.color[0], splatA.color[1], splatA.color[2]);
          gl.uniform1f(u.uSplatRadiusA, splatA.radius);
        } else {
          gl.uniform2f(u.uSplatPosA, 0.5, 0.5);
          gl.uniform3f(u.uSplatColorA, 0, 0, 0);
          gl.uniform1f(u.uSplatRadiusA, 0);
        }
        if (splatB) {
          gl.uniform2f(u.uSplatPosB, splatB.x, splatB.y);
          gl.uniform3f(u.uSplatColorB, splatB.color[0], splatB.color[1], splatB.color[2]);
          gl.uniform1f(u.uSplatRadiusB, splatB.radius);
        } else {
          gl.uniform2f(u.uSplatPosB, 0.5, 0.5);
          gl.uniform3f(u.uSplatColorB, 0, 0, 0);
          gl.uniform1f(u.uSplatRadiusB, 0);
        }
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
        swap();
      };

      const render = () => {
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.useProgram(displayProgram.program);
        bindTexture(gl, targetA.read.texture, 0);
        gl.uniform1i(displayProgram.uniforms.uTexture, 0);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      };

      const seed = () => {
        clearTarget(targetA.read);
        clearTarget(targetA.write);
        for (let i = 0; i < 12; i++) {
          runFeedback({
            splatA: {
              x: 0.08 + Math.random() * 0.84,
              y: 0.1 + Math.random() * 0.8,
              color: pickPuddleColor(),
              radius: 0.003 + Math.random() * 0.008,
            },
          });
        }
        for (let i = 0; i < 20; i++) runFeedback({ dt: 1 / 60 });
        render();
      };

      const pointer = { x: 0.5, y: 0.5, active: false, strength: 0, color: pickPuddleColor(), colorTime: 0 };
      const pendingDrips = [];
      let nextDrip = 0;
      let rafId = 0;
      let lastTs = 0;
      let active = true;

      const resize = () => {
        const rect = section.getBoundingClientRect();
        const w = Math.max(1, Math.round(rect.width));
        const h = Math.max(1, Math.round(rect.height));
        const dpr = Math.min(window.devicePixelRatio || 1, 1.25);
        const bw = Math.max(2, Math.round(w * dpr));
        const bh = Math.max(2, Math.round(h * dpr));
        if (canvas.width === bw && canvas.height === bh && targetA.read) return;
        canvas.width = bw;
        canvas.height = bh;
        allocate();
        seed();
      };

      const stop = () => {
        if (!rafId) return;
        window.cancelAnimationFrame(rafId);
        rafId = 0;
      };

      const loop = (ts) => {
        rafId = 0;
        if (!active || reducedMotion.matches) return;
        rafId = window.requestAnimationFrame(loop);
        if (ts - lastTs < 32) return;
        const dt = clamp((ts - lastTs) / 1000, 0.008, 0.033);
        lastTs = ts;
        const targetStrength = pointer.active ? 0.85 : 0;
        pointer.strength += (targetStrength - pointer.strength) * 0.08;
        if (pointer.active && ts - pointer.colorTime > 700) {
          pointer.color = pickPuddleColor();
          pointer.colorTime = ts;
        }
        let splatA = null;
        if (pointer.active && pointer.strength > 0.04) {
          splatA = {
            x: pointer.x,
            y: pointer.y,
            color: pointer.color.map((c) => c * 0.5),
            radius: 0.0013,
          };
        }
        let splatB = null;
        if (pendingDrips.length) {
          splatB = pendingDrips.shift();
        } else if (ts > nextDrip) {
          nextDrip = ts + 1100 + Math.random() * 1200;
          splatB = {
            x: 0.06 + Math.random() * 0.88,
            y: 0.08 + Math.random() * 0.84,
            color: pickPuddleColor().map((c) => c * 1.05),
            radius: 0.004 + Math.random() * 0.005,
          };
        }
        runFeedback({
          pointerX: pointer.x,
          pointerY: pointer.y,
          pointerStrength: pointer.strength,
          splatA,
          splatB,
          dt: Math.min(dt, 0.022),
        });
        render();
      };

      const start = () => {
        if (rafId || !active || reducedMotion.matches || document.hidden) return;
        lastTs = 0;
        rafId = window.requestAnimationFrame(loop);
      };

      const setPointer = (event) => {
        const rect = section.getBoundingClientRect();
        pointer.x = clamp((event.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
        pointer.y = clamp(1 - (event.clientY - rect.top) / Math.max(1, rect.height), 0, 1);
      };
      section.addEventListener(
        "pointermove",
        (event) => {
          if (reducedMotion.matches) return;
          setPointer(event);
          if (!pointer.active) {
            pointer.active = true;
            pointer.color = pickPuddleColor();
            pointer.colorTime = performance.now();
          }
        },
        { passive: true }
      );
      section.addEventListener("pointerleave", () => {
        pointer.active = false;
      });
      section.addEventListener(
        "pointerdown",
        (event) => {
          if (reducedMotion.matches) return;
          if (event.target.closest("a, button")) return;
          setPointer(event);
          pointer.active = true;
          for (let i = 0; i < 2; i++) {
            pendingDrips.push({
              x: clamp(pointer.x + (Math.random() - 0.5) * 0.06, 0.02, 0.98),
              y: clamp(pointer.y + (Math.random() - 0.5) * 0.06, 0.02, 0.98),
              color: pickPuddleColor(),
              radius: 0.0025 + Math.random() * 0.004,
            });
          }
        },
        { passive: true }
      );

      resize();
      observeVisibility(section, (visible) => {
        active = visible;
        if (!visible) stop();
        else if (reducedMotion.matches) render();
        else start();
      });
      if ("ResizeObserver" in window) {
        const observer = new ResizeObserver(() => resize());
        observer.observe(section);
      } else {
        window.addEventListener("resize", resize);
      }
      reducedMotion.addEventListener?.("change", () => {
        stop();
        if (reducedMotion.matches) {
          resize();
        } else if (active) start();
      });
      nextDrip = performance.now() + 900;
    } catch {}
  };

  /* ─── Language low-poly constellation field ───────────────────────── */
  const initConstellationField = () => {
    const section = $(".language");
    const canvas = $("[data-constellation-field]");
    if (!section || !canvas || !canvas.getContext) return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    const palette = [
      { hue: 0.58, weight: 0.36 },
      { hue: 0.51, weight: 0.16 },
      { hue: 0.75, weight: 0.18 },
      { hue: 0.4, weight: 0.12 },
      { hue: 0.88, weight: 0.1 },
      { hue: 0.08, weight: 0.08 },
    ];
    const pickHue = () => {
      let r = Math.random();
      for (const entry of palette) {
        if (r < entry.weight) return entry.hue + (Math.random() - 0.5) * 0.04;
        r -= entry.weight;
      }
      return 0.58;
    };
    const makeParticle = (x, y) => {
      const rgb = hsvToRgb(pickHue(), 0.58 + Math.random() * 0.32, 0.78 + Math.random() * 0.22).map((v) => Math.round(v * 255));
      const speed = 8 + Math.random() * 16;
      const angle = Math.random() * Math.PI * 2;
      return {
        x,
        y,
        vx: Math.cos(angle) * speed,
        vy: Math.sin(angle) * speed,
        r: 1.4 + Math.random() * 1.4,
        rgb,
        line: `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, 0.24)`,
        fill: `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, 0.055)`,
        dot: `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, 0.92)`,
        burst: 0,
      };
    };

    let width = 1;
    let height = 1;
    let particles = [];
    let linkDist = 120;
    let rafId = 0;
    let lastTs = 0;
    let frame = 0;
    let active = true;
    let ready = false;
    const pointerState = { x: 0, y: 0, active: false };

    const seed = () => {
      const count = clamp(Math.round((width * height) / 14000), 42, 120);
      particles = [];
      for (let i = 0; i < count; i++) {
        particles.push(makeParticle(Math.random() * width, Math.random() * height));
      }
      linkDist = clamp(Math.min(width, height) * 0.12, 70, 120);
    };

    const resize = () => {
      const rect = canvas.getBoundingClientRect();
      width = Math.max(1, Math.round(rect.width));
      height = Math.max(1, Math.round(rect.height));
      const pixelBudget = 1500000;
      const rawScale = Math.min(window.devicePixelRatio || 1, 1.5) * 0.62;
      const budgetScale = Math.sqrt(pixelBudget / Math.max(1, width * height));
      const scale = Math.min(rawScale, budgetScale);
      const bw = Math.max(2, Math.round(width * scale));
      const bh = Math.max(2, Math.round(height * scale));
      if (canvas.width === bw && canvas.height === bh && ready) return;
      canvas.width = bw;
      canvas.height = bh;
      ctx.setTransform(scale, 0, 0, scale, 0, 0);
      seed();
      ready = true;
      drawStatic();
    };

    const drawStatic = () => {
      if (!ready) return;
      render(0);
    };

    const render = (dt) => {
      if (!ready) return;
      if (dt > 0) {
        for (const p of particles) {
          if (pointerState.active) {
            const dx = p.x - pointerState.x;
            const dy = p.y - pointerState.y;
            const d = Math.hypot(dx, dy) || 1;
            if (d < 170) {
              const force = (1 - d / 170) * 26;
              p.vx += (dx / d) * force * dt;
              p.vy += (dy / d) * force * dt;
            }
          }
          if (p.burst > 0) {
            p.burst = Math.max(0, p.burst - dt);
          }
          p.x += p.vx * dt;
          p.y += p.vy * dt;
          const drag = Math.pow(0.995, dt * 60);
          p.vx *= drag;
          p.vy *= drag;
          if (Math.hypot(p.vx, p.vy) < 6) {
            const speed = 12;
            const angle = Math.random() * Math.PI * 2;
            p.vx = Math.cos(angle) * speed;
            p.vy = Math.sin(angle) * speed;
          }
          if (p.x < -10) p.x = width + 10;
          else if (p.x > width + 10) p.x = -10;
          if (p.y < -10) p.y = height + 10;
          else if (p.y > height + 10) p.y = -10;
        }
      }

      ctx.clearRect(0, 0, width, height);
      ctx.lineWidth = 1;
      const n = particles.length;
      const maxTriangles = clamp(Math.round((width * height) / 7000), 42, 160);
      let triangles = 0;
      const offset = frame % Math.max(1, n);
      frame++;

      ctx.globalCompositeOperation = "lighter";
      for (let step = 0; step < n; step++) {
        const i = (step + offset) % n;
        const p = particles[i];
        const neighbors = [];
        for (let j = 0; j < n; j++) {
          if (i === j) continue;
          const q = particles[j];
          const dx = q.x - p.x;
          const dy = q.y - p.y;
          const dist2 = dx * dx + dy * dy;
          if (dist2 < linkDist * linkDist) {
            neighbors.push({ q, dist: Math.sqrt(dist2) });
          }
        }
        neighbors.sort((a, b) => a.dist - b.dist);
        const near = neighbors.slice(0, 5);
        for (const link of near) {
          ctx.strokeStyle = p.line;
          ctx.globalAlpha = 1 - link.dist / linkDist;
          ctx.beginPath();
          ctx.moveTo(p.x, p.y);
          ctx.lineTo(link.q.x, link.q.y);
          ctx.stroke();
        }
        for (let a = 0; a < near.length && triangles < maxTriangles; a++) {
          for (let b = a + 1; b < near.length && triangles < maxTriangles; b++) {
            const q1 = near[a].q;
            const q2 = near[b].q;
            const dx = q2.x - q1.x;
            const dy = q2.y - q1.y;
            if (dx * dx + dy * dy > linkDist * linkDist) continue;
            ctx.globalAlpha = 1;
            ctx.fillStyle = p.fill;
            ctx.strokeStyle = p.line;
            ctx.beginPath();
            ctx.moveTo(p.x, p.y);
            ctx.lineTo(q1.x, q1.y);
            ctx.lineTo(q2.x, q2.y);
            ctx.closePath();
            ctx.fill();
            ctx.stroke();
            triangles++;
          }
        }
      }
      ctx.globalAlpha = 1;
      ctx.globalCompositeOperation = "source-over";
      for (const p of particles) {
        ctx.fillStyle = p.dot;
        ctx.beginPath();
        ctx.arc(p.x, p.y, p.r, 0, Math.PI * 2);
        ctx.fill();
      }
      ctx.globalCompositeOperation = "source-over";
    };

    const stop = () => {
      if (!rafId) return;
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    };
    const loop = (ts) => {
      rafId = 0;
      if (!active || reducedMotion.matches) return;
      rafId = window.requestAnimationFrame(loop);
      if (ts - lastTs < 36) return;
      const dt = clamp((ts - lastTs) / 1000, 0.01, 0.06);
      lastTs = ts;
      render(dt);
    };
    const start = () => {
      if (rafId || !active || reducedMotion.matches || document.hidden) return;
      lastTs = 0;
      rafId = window.requestAnimationFrame(loop);
    };

    const setPointer = (event) => {
      const rect = canvas.getBoundingClientRect();
      pointerState.x = event.clientX - rect.left;
      pointerState.y = event.clientY - rect.top;
      pointerState.active = true;
    };
    section.addEventListener(
      "pointermove",
      (event) => {
        if (reducedMotion.matches) return;
        setPointer(event);
      },
      { passive: true }
    );
    section.addEventListener("pointerleave", () => {
      pointerState.active = false;
    });
    section.addEventListener(
      "pointerdown",
      (event) => {
        if (reducedMotion.matches) return;
        if (event.target.closest("a, button, .code, .feature-visual")) return;
        setPointer(event);
        for (let i = 0; i < 4; i++) {
          const p = makeParticle(
            clamp(pointerState.x + (Math.random() - 0.5) * 70, 0, width),
            clamp(pointerState.y + (Math.random() - 0.5) * 70, 0, height)
          );
          p.vx = (Math.random() - 0.5) * 60;
          p.vy = (Math.random() - 0.5) * 60;
          particles.push(p);
        }
        if (particles.length > 200) particles.splice(0, particles.length - 200);
      },
      { passive: true }
    );

    resize();
    observeVisibility(section, (visible) => {
      active = visible;
      if (!visible) stop();
      else if (reducedMotion.matches) drawStatic();
      else start();
    });
    if ("ResizeObserver" in window) {
      const observer = new ResizeObserver(() => {
        resize();
        if (reducedMotion.matches) drawStatic();
      });
      observer.observe(canvas);
    } else {
      window.addEventListener("resize", resize);
    }
    window.addEventListener("resize", resize);
    reducedMotion.addEventListener?.("change", () => {
      stop();
      if (reducedMotion.matches) {
        resize();
        drawStatic();
      } else if (active) start();
    });

  };

  /* ─── Footer neon-tube cursor field ───────────────────────────────── */
  const initFooterNeon = () => {
    const section = $(".site-footer");
    const canvas = $("[data-footer-neon]");
    if (!section || !canvas || !canvas.getContext) return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    const tubeDefs = [
      { color: [59, 130, 246], core: [219, 234, 254], lag: 0.085, trail: 66, phase: 0, width: 1 },
      { color: [56, 189, 248], core: [224, 242, 254], lag: 0.062, trail: 54, phase: 1.8, width: 0.82 },
      { color: [139, 92, 246], core: [237, 233, 254], lag: 0.048, trail: 44, phase: 3.2, width: 0.72 },
    ];
    let width = 1;
    let height = 1;
    let dpr = 1;
    let rafId = 0;
    let lastTs = 0;
    let active = true;
    let pointerActive = false;
    const pointer = { x: 0, y: 0 };

    const getIdle = (now) => {
      const t = now * 0.001;
      return {
        x: width * (0.64 + 0.22 * Math.sin(t * 0.55 + 0.4) + 0.06 * Math.sin(t * 1.25 + 1.1)),
        y: height * (0.48 + 0.24 * Math.sin(t * 0.78 + 0.7) + 0.05 * Math.cos(t * 1.1)),
      };
    };

    const tubes = tubeDefs.map((def) => ({
      ...def,
      points: [],
      head: { x: 0, y: 0 },
      seeded: false,
    }));

    const seedTrail = (now) => {
      const scale = clamp(width / 1100, 0.65, 1.15);
      tubes.forEach((tube, index) => {
        tube.points = [];
        const idle = getIdle(now);
        const head = { x: idle.x, y: idle.y };
        tube.head = head;
        for (let i = 0; i < tube.trail; i++) {
          const age = (tube.trail - i) * 0.012;
          const p = getIdle(now - age * 1000);
          const wave = 18 * scale * Math.sin(i * 0.11 + tube.phase);
          tube.points.push({
            x: p.x + Math.cos(i * 0.18 + tube.phase) * wave + (index - 1) * 8,
            y: p.y + Math.sin(i * 0.16 + tube.phase) * wave,
          });
        }
        tube.points[tube.points.length - 1] = { x: head.x, y: head.y };
        tube.seeded = true;
      });
    };

    const resize = () => {
      const rect = section.getBoundingClientRect();
      width = Math.max(1, Math.round(rect.width));
      height = Math.max(1, Math.round(rect.height));
      dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      const bw = Math.max(2, Math.round(width * dpr));
      const bh = Math.max(2, Math.round(height * dpr));
      if (canvas.width === bw && canvas.height === bh && tubes[0].seeded) return;
      canvas.width = bw;
      canvas.height = bh;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, width, height);
      seedTrail(performance.now() + 1400);
    };

    const drawCurve = (points) => {
      const path = new Path2D();
      if (points.length < 2) return path;
      path.moveTo(points[0].x, points[0].y);
      for (let i = 1; i < points.length - 1; i++) {
        const xc = (points[i].x + points[i + 1].x) * 0.5;
        const yc = (points[i].y + points[i + 1].y) * 0.5;
        path.quadraticCurveTo(points[i].x, points[i].y, xc, yc);
      }
      const last = points[points.length - 1];
      path.lineTo(last.x, last.y);
      return path;
    };

    const render = (now, animate) => {
      if (animate) {
        ctx.globalCompositeOperation = "destination-out";
        ctx.fillStyle = "rgba(0, 0, 0, 0.3)";
        ctx.fillRect(0, 0, width, height);
      } else {
        ctx.globalCompositeOperation = "source-over";
        ctx.clearRect(0, 0, width, height);
      }
      const target = pointerActive ? pointer : getIdle(now);
      const scale = clamp(width / 1100, 0.65, 1.15);

      if (animate) {
        tubes.forEach((tube, index) => {
          const leader = index === 0 ? target : tubes[index - 1].head;
          const wave = 12 * scale * Math.sin(now * 0.0012 + tube.phase);
          const tx = leader.x + Math.cos(now * 0.0009 + tube.phase) * wave;
          const ty = leader.y + Math.sin(now * 0.0011 + tube.phase * 1.3) * wave;
          const ease = 1 - Math.pow(1 - tube.lag, 2);
          tube.head.x += (tx - tube.head.x) * ease;
          tube.head.y += (ty - tube.head.y) * ease;
          const last = tube.points[tube.points.length - 1];
          if (!last || Math.hypot(tube.head.x - last.x, tube.head.y - last.y) > 0.7) {
            tube.points.push({ x: tube.head.x, y: tube.head.y });
            if (tube.points.length > tube.trail) tube.points.shift();
          }
        });
      }

      ctx.globalCompositeOperation = "lighter";
      ctx.lineCap = "round";
      ctx.lineJoin = "round";
      tubes.forEach((tube) => {
        const path = drawCurve(tube.points);
        const [r, g, b] = tube.color;
        const core = tube.core;
        const passes = [
          [26 * scale * tube.width, `rgba(${r}, ${g}, ${b}, 0.035)`],
          [15 * scale * tube.width, `rgba(${r}, ${g}, ${b}, 0.06)`],
          [8.5 * scale * tube.width, `rgba(${r}, ${g}, ${b}, 0.13)`],
          [4 * scale * tube.width, `rgba(${r}, ${g}, ${b}, 0.48)`],
          [1.7 * scale * tube.width, `rgba(${core[0]}, ${core[1]}, ${core[2]}, 0.94)`],
        ];
        for (const [lineWidth, color] of passes) {
          ctx.lineWidth = lineWidth;
          ctx.strokeStyle = color;
          ctx.stroke(path);
        }
      });
      ctx.globalCompositeOperation = "source-over";
    };

    const stop = () => {
      if (!rafId) return;
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    };
    const loop = (ts) => {
      rafId = 0;
      if (!active || reducedMotion.matches) return;
      rafId = window.requestAnimationFrame(loop);
      if (ts - lastTs < 32) return;
      lastTs = ts;
      render(ts, true);
    };
    const start = () => {
      if (rafId || !active || reducedMotion.matches || document.hidden) return;
      lastTs = 0;
      rafId = window.requestAnimationFrame(loop);
    };

    section.addEventListener(
      "pointermove",
      (event) => {
        if (reducedMotion.matches) return;
        const rect = section.getBoundingClientRect();
        pointer.x = clamp(event.clientX - rect.left, 0, width);
        pointer.y = clamp(event.clientY - rect.top, 0, height);
        pointerActive = true;
      },
      { passive: true }
    );
    section.addEventListener("pointerleave", () => {
      pointerActive = false;
    });

    resize();
    observeVisibility(section, (visible) => {
      active = visible;
      if (!visible) stop();
      else if (reducedMotion.matches) render(performance.now(), false);
      else start();
    });
    if ("ResizeObserver" in window) {
      const observer = new ResizeObserver(() => {
        resize();
        if (reducedMotion.matches || !active) render(performance.now(), false);
      });
      observer.observe(section);
    } else {
      window.addEventListener("resize", resize);
    }
    reducedMotion.addEventListener?.("change", () => {
      stop();
      if (reducedMotion.matches) {
        seedTrail(performance.now());
        render(performance.now(), false);
      } else if (active) start();
    });
    seedTrail(performance.now() + 1400);
    render(performance.now(), false);

  };

  /* ─── Closing Voronoi stained-glass field ─────────────────────────── */
  const initVoronoiGlass = () => {
    const section = $(".closing");
    const canvas = $("[data-voronoi-field]");
    if (!section || !canvas || !canvas.getContext) return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    const palette = [
      { hue: 0.58, sat: 0.8 },
      { hue: 0.51, sat: 0.82 },
      { hue: 0.66, sat: 0.78 },
      { hue: 0.74, sat: 0.72 },
      { hue: 0.43, sat: 0.72 },
      { hue: 0.88, sat: 0.72 },
      { hue: 0.1, sat: 0.68 },
    ];
    let width = 1;
    let height = 1;
    let scale = 1;
    let points = [];
    let rafId = 0;
    let lastTs = 0;
    let active = false;
    let time = 0;
    let pulse = 0;
    const pointerState = { x: 0, y: 0, active: false };

    const makePoint = (x, y) => {
      const entry = palette[Math.floor(Math.random() * palette.length)];
      const hue = entry.hue + (Math.random() - 0.5) * 0.05;
      const rgb = hsvToRgb(hue, entry.sat + Math.random() * 0.14, 0.72 + Math.random() * 0.22).map((v) => Math.round(v * 255));
      const speed = 5 + Math.random() * 10;
      const angle = Math.random() * Math.PI * 2;
      return {
        x,
        y,
        vx: Math.cos(angle) * speed,
        vy: Math.sin(angle) * speed,
        rgb,
        phase: Math.random() * Math.PI * 2,
      };
    };

    const seed = () => {
      const count = clamp(Math.round((width * height) / 11000), 22, 64);
      points = [];
      for (let i = 0; i < count; i++) {
        points.push(makePoint(Math.random() * width, Math.random() * height));
      }
    };

    const clipHalfPlane = (poly, nx, ny, mx, my) => {
      if (!poly.length) return poly;
      const out = [];
      for (let i = 0; i < poly.length; i++) {
        const a = poly[i];
        const b = poly[(i + 1) % poly.length];
        const da = (a.x - mx) * nx + (a.y - my) * ny;
        const db = (b.x - mx) * nx + (b.y - my) * ny;
        const insideA = da <= 0;
        const insideB = db <= 0;
        if (insideA) out.push(a);
        if (insideA !== insideB) {
          const t = da / (da - db);
          out.push({ x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t });
        }
      }
      return out;
    };

    const computeCell = (index) => {
      const p = points[index];
      let poly = [
        { x: -40, y: -40 },
        { x: width + 40, y: -40 },
        { x: width + 40, y: height + 40 },
        { x: -40, y: height + 40 },
      ];
      for (let j = 0; j < points.length; j++) {
        if (j === index) continue;
        const q = points[j];
        const nx = q.x - p.x;
        const ny = q.y - p.y;
        if (nx * nx + ny * ny < 0.01) continue;
        poly = clipHalfPlane(poly, nx, ny, (p.x + q.x) * 0.5, (p.y + q.y) * 0.5);
        if (poly.length < 3) break;
      }
      return poly;
    };

    const render = (dt) => {
      if (dt > 0) {
        time += dt;
        for (const p of points) {
          if (pointerState.active) {
            const dx = p.x - pointerState.x;
            const dy = p.y - pointerState.y;
            const d = Math.hypot(dx, dy) || 1;
            if (d < 150) {
              const force = (1 - d / 150) * 34;
              p.vx += (dx / d) * force * dt;
              p.vy += (dy / d) * force * dt;
            }
          }
          p.x += p.vx * dt;
          p.y += p.vy * dt;
          const drag = Math.pow(0.996, dt * 60);
          p.vx *= drag;
          p.vy *= drag;
          if (Math.hypot(p.vx, p.vy) < 5) {
            const angle = Math.random() * Math.PI * 2;
            p.vx = Math.cos(angle) * 10;
            p.vy = Math.sin(angle) * 10;
          }
          if (p.x < -20) p.x = width + 20;
          else if (p.x > width + 20) p.x = -20;
          if (p.y < -20) p.y = height + 20;
          else if (p.y > height + 20) p.y = -20;
        }
        pulse = Math.max(0, pulse - dt * 1.6);
      }

      ctx.clearRect(0, 0, width, height);
      const cells = points.map((_, index) => computeCell(index));
      const lightX = pointerState.active ? pointerState.x : width * (0.68 + 0.12 * Math.sin(time * 0.35));
      const lightY = pointerState.active ? pointerState.y : height * (0.48 + 0.16 * Math.cos(time * 0.28));
      const lightRadius = Math.max(width, height) * 0.65;

      for (let i = 0; i < cells.length; i++) {
        const poly = cells[i];
        if (poly.length < 3) continue;
        const p = points[i];
        const [r, g, b] = p.rgb;
        let cx = 0;
        let cy = 0;
        for (const v of poly) {
          cx += v.x;
          cy += v.y;
        }
        cx /= poly.length;
        cy /= poly.length;
        const light = Math.max(0, 1 - Math.hypot(cx - lightX, cy - lightY) / lightRadius);
        const shimmer = 0.76 + 0.24 * Math.sin(time * 1.1 + p.phase);
        const alpha = (0.12 + light * 0.2 + pulse * 0.06) * shimmer;

        ctx.beginPath();
        ctx.moveTo(poly[0].x, poly[0].y);
        for (let k = 1; k < poly.length; k++) ctx.lineTo(poly[k].x, poly[k].y);
        ctx.closePath();
        ctx.fillStyle = `rgba(${r}, ${g}, ${b}, ${alpha})`;
        ctx.fill();

        const inner = poly.map((v) => ({
          x: cx + (v.x - cx) * 0.72,
          y: cy + (v.y - cy) * 0.72,
        }));
        ctx.beginPath();
        ctx.moveTo(inner[0].x, inner[0].y);
        for (let k = 1; k < inner.length; k++) ctx.lineTo(inner[k].x, inner[k].y);
        ctx.closePath();
        ctx.fillStyle = `rgba(255, 255, 255, ${0.025 + light * 0.055})`;
        ctx.fill();

        ctx.beginPath();
        ctx.moveTo(poly[0].x, poly[0].y);
        for (let k = 1; k < poly.length; k++) ctx.lineTo(poly[k].x, poly[k].y);
        ctx.closePath();
        ctx.lineJoin = "round";
        ctx.lineWidth = 1.6;
        ctx.strokeStyle = "rgba(4, 8, 15, 0.72)";
        ctx.stroke();
        ctx.lineWidth = 0.8;
        ctx.strokeStyle = `rgba(${Math.min(255, r + 90)}, ${Math.min(255, g + 90)}, ${Math.min(255, b + 90)}, ${0.08 + light * 0.36})`;
        ctx.stroke();
      }

      if (pulse > 0) {
        ctx.beginPath();
        ctx.arc(pointerState.x, pointerState.y, (1 - pulse) * 140 + 8, 0, Math.PI * 2);
        ctx.strokeStyle = `rgba(138, 180, 255, ${pulse * 0.35})`;
        ctx.lineWidth = 1.4;
        ctx.stroke();
      }
    };

    const resize = () => {
      const rect = section.getBoundingClientRect();
      width = Math.max(1, Math.round(rect.width));
      height = Math.max(1, Math.round(rect.height));
      const pixelBudget = 1400000;
      const rawScale = Math.min(window.devicePixelRatio || 1, 1.5) * 0.85;
      const budgetScale = Math.sqrt(pixelBudget / Math.max(1, width * height));
      scale = Math.min(rawScale, budgetScale);
      const bw = Math.max(2, Math.round(width * scale));
      const bh = Math.max(2, Math.round(height * scale));
      if (canvas.width === bw && canvas.height === bh && points.length) return;
      canvas.width = bw;
      canvas.height = bh;
      ctx.setTransform(scale, 0, 0, scale, 0, 0);
      seed();
      render(0);
    };

    const stop = () => {
      if (!rafId) return;
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    };
    const loop = (ts) => {
      rafId = 0;
      if (!active || reducedMotion.matches) return;
      rafId = window.requestAnimationFrame(loop);
      if (ts - lastTs < 32) return;
      const dt = clamp((ts - lastTs) / 1000, 0.01, 0.05);
      lastTs = ts;
      render(dt);
    };
    const start = () => {
      if (rafId || !active || reducedMotion.matches || document.hidden) return;
      lastTs = 0;
      rafId = window.requestAnimationFrame(loop);
    };

    section.addEventListener(
      "pointermove",
      (event) => {
        if (reducedMotion.matches) return;
        const rect = section.getBoundingClientRect();
        pointerState.x = clamp(event.clientX - rect.left, 0, width);
        pointerState.y = clamp(event.clientY - rect.top, 0, height);
        pointerState.active = true;
      },
      { passive: true }
    );
    section.addEventListener("pointerleave", () => {
      pointerState.active = false;
    });
    section.addEventListener(
      "pointerdown",
      (event) => {
        if (reducedMotion.matches) return;
        if (event.target.closest("a, button")) return;
        const rect = section.getBoundingClientRect();
        pointerState.x = clamp(event.clientX - rect.left, 0, width);
        pointerState.y = clamp(event.clientY - rect.top, 0, height);
        pointerState.active = true;
        pulse = 1;
        for (const p of points) {
          const dx = p.x - pointerState.x;
          const dy = p.y - pointerState.y;
          const d = Math.hypot(dx, dy) || 1;
          if (d < 220) {
            const force = (1 - d / 220) * 180;
            p.vx += (dx / d) * force;
            p.vy += (dy / d) * force;
          }
        }
      },
      { passive: true }
    );

    resize();
    observeVisibility(section, (visible) => {
      active = visible;
      if (!visible) stop();
      else if (reducedMotion.matches) render(0);
      else start();
    });
    if ("ResizeObserver" in window) {
      const observer = new ResizeObserver(() => {
        resize();
        if (reducedMotion.matches || !active) render(0);
      });
      observer.observe(section);
    } else {
      window.addEventListener("resize", resize);
    }
    reducedMotion.addEventListener?.("change", () => {
      stop();
      if (reducedMotion.matches) render(0);
      else if (active) start();
    });
  };

  /* ─── Feature index shape spinners (cli-spinners Shapes) ──────────── */
  const initFeatureSpinners = () => {
    const indexes = $$(".feature-index");
    if (!indexes.length) return;
    const shapeSpinners = [
      { name: "star", interval: 70, frames: ["✶", "✸", "✹", "✺", "✹", "✷"] },
      { name: "balloon", interval: 140, frames: [" ", ".", "o", "O", "@", "*", " "] },
      { name: "balloon2", interval: 120, frames: [".", "o", "O", "°", "O", "o", "."] },
      { name: "arc", interval: 100, frames: ["◜", "◠", "◝", "◞", "◡", "◟"] },
      { name: "circle", interval: 120, frames: ["◡", "⊙", "◠"] },
      { name: "circleQuarters", interval: 120, frames: ["◴", "◷", "◶", "◵"] },
      { name: "circleHalves", interval: 50, frames: ["◐", "◓", "◑", "◒"] },
      { name: "toggle", interval: 250, frames: ["⊶", "⊷"] },
      { name: "toggle6", interval: 300, frames: ["ဝ", "၀"] },
      { name: "toggle7", interval: 80, frames: ["⦾", "⦿"] },
      { name: "toggle8", interval: 100, frames: ["◍", "◌"] },
      { name: "toggle9", interval: 100, frames: ["◉", "◎"] },
      { name: "toggle10", interval: 100, frames: ["㊂", "㊀", "㊁"] },
      { name: "toggle11", interval: 50, frames: ["⧇", "⧆"] },
      { name: "toggle12", interval: 120, frames: ["☗", "☖"] },
      { name: "point", interval: 125, frames: ["∙∙∙", "●∙∙", "∙●∙", "∙∙●", "∙∙∙"] },
    ];
    const pool = shapeSpinners.slice();
    for (let i = pool.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [pool[i], pool[j]] = [pool[j], pool[i]];
    }
    const entries = indexes.map((container, index) => {
      const def = pool[index % pool.length];
      const spinner = document.createElement("span");
      spinner.className = "feature-spinner";
      spinner.setAttribute("aria-hidden", "true");
      spinner.dataset.spinner = def.name;
      spinner.dataset.frame = def.frames[0];
      container.appendChild(spinner);
      return { el: spinner, row: container.closest(".feature-row"), def, frameIndex: 0, last: 0 };
    });
    if (reducedMotion.matches) return;

    let rafId = 0;
    const visible = new Set();
    const tick = (ts) => {
      rafId = 0;
      if (reducedMotion.matches || document.hidden) return;
      let anyVisible = false;
      for (const entry of entries) {
        if (!entry.row || !visible.has(entry.row)) continue;
        anyVisible = true;
        if (!entry.last) entry.last = ts;
        const elapsed = ts - entry.last;
        if (elapsed >= entry.def.interval) {
          const steps = Math.floor(elapsed / entry.def.interval);
          entry.frameIndex = (entry.frameIndex + steps) % entry.def.frames.length;
          entry.el.dataset.frame = entry.def.frames[entry.frameIndex];
          entry.last += steps * entry.def.interval;
        }
      }
      if (anyVisible) rafId = window.requestAnimationFrame(tick);
    };
    const start = () => {
      if (rafId || reducedMotion.matches || document.hidden || !visible.size) return;
      rafId = window.requestAnimationFrame(tick);
    };
    if ("IntersectionObserver" in window) {
      const observer = new IntersectionObserver(
        (records) => {
          records.forEach((record) => {
            if (record.isIntersecting) {
              visible.add(record.target);
              start();
            } else {
              visible.delete(record.target);
            }
          });
        },
        { threshold: 0 }
      );
      entries.forEach((entry) => {
        if (entry.row) observer.observe(entry.row);
      });
    } else {
      entries.forEach((entry) => {
        if (entry.row) visible.add(entry.row);
      });
      start();
    }
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        if (rafId) {
          window.cancelAnimationFrame(rafId);
          rafId = 0;
        }
      } else {
        entries.forEach((entry) => {
          entry.last = 0;
        });
        start();
      }
    });
    reducedMotion.addEventListener?.("change", (event) => {
      if (event.matches) {
        if (rafId) {
          window.cancelAnimationFrame(rafId);
          rafId = 0;
        }
        entries.forEach((entry) => {
          entry.frameIndex = 0;
          entry.el.dataset.frame = entry.def.frames[0];
        });
      } else {
        entries.forEach((entry) => {
          entry.last = 0;
        });
        start();
      }
    });
  };

  /* ─── Pretext-style glyph swarm on feature paragraphs ─────────────── */
  const initGlyphSwarm = () => {
    if (reducedMotion.matches) return;
    const paragraphs = $$(".feature-copy p, .section-head > p:nth-child(3), .hero-sub");
    if (!paragraphs.length) return;

    const makeGlyphs = (p) => {
      const glyphs = [];
      const wrapText = (node) => {
        const text = node.textContent || "";
        const fragment = document.createDocumentFragment();
        for (const part of text.split(/(\s+)/)) {
          if (!part) continue;
          if (/^\s+$/.test(part)) {
            fragment.appendChild(document.createTextNode(part));
            continue;
          }
          const word = document.createElement("span");
          word.className = "glyph-word";
          for (const ch of Array.from(part)) {
            const span = document.createElement("span");
            span.className = "glyph";
            span.textContent = ch;
            word.appendChild(span);
            glyphs.push({ el: span, cx: 0, cy: 0, x: 0, y: 0, vx: 0, vy: 0, rot: 0, vr: 0 });
          }
          fragment.appendChild(word);
        }
        if (node.parentNode) node.parentNode.replaceChild(fragment, node);
      };
      const walk = (node) => {
        if (node.nodeType === Node.TEXT_NODE) {
          wrapText(node);
          return;
        }
        if (node.nodeType === Node.ELEMENT_NODE) {
          Array.from(node.childNodes).forEach(walk);
        }
      };
      Array.from(p.childNodes).forEach(walk);
      return glyphs;
    };

    const entries = paragraphs.map((p, entryIndex) => {
      const glyphs = makeGlyphs(p);
      glyphs.forEach((g, glyphIndex) => {
        g.hueOffset = (glyphIndex / Math.max(1, glyphs.length)) * 105;
        g.el.style.setProperty("--glyph-offset", g.hueOffset.toFixed(1));
      });
      return {
        p,
        glyphs,
        entryIndex,
        pointerActive: false,
        px: 0,
        py: 0,
        entered: false,
        active: false,
      };
    });

    const resetGlyph = (g) => {
      g.x = 0;
      g.y = 0;
      g.vx = 0;
      g.vy = 0;
      g.rot = 0;
      g.vr = 0;
      g.el.style.transform = "";
    };

    const measure = (entry) => {
      if (entry.active) {
        entry.glyphs.forEach(resetGlyph);
      }
      const rect = entry.p.getBoundingClientRect();
      for (const g of entry.glyphs) {
        const r = g.el.getBoundingClientRect();
        g.cx = r.left - rect.left + r.width / 2;
        g.cy = r.top - rect.top + r.height / 2;
      }
    };

    const activeSet = new Set();
    let rafId = 0;
    let lastTs = 0;
    const settleEntry = (entry) => {
      entry.glyphs.forEach(resetGlyph);
      entry.active = false;
      entry.pointerActive = false;
      entry.p.classList.remove("is-swarming");
      activeSet.delete(entry);
    };
    const wake = (entry) => {
      if (reducedMotion.matches) return;
      entry.active = true;
      entry.p.classList.add("is-swarming");
      activeSet.add(entry);
      if (!rafId) {
        lastTs = 0;
        rafId = window.requestAnimationFrame(tick);
      }
    };
    const tick = (ts) => {
      rafId = 0;
      if (reducedMotion.matches) {
        activeSet.forEach(settleEntry);
        return;
      }
      const dt = Math.min(0.032, lastTs ? (ts - lastTs) / 1000 : 1 / 60);
      lastTs = ts;
      for (const entry of activeSet) {
        let moving = false;
        const stiffness = 150;
        const damping = 15;
        for (const g of entry.glyphs) {
          if (entry.pointerActive) {
            const dx = g.cx - entry.px;
            const dy = g.cy - entry.py;
            const dist = Math.hypot(dx, dy) || 1;
            const radius = 105;
            if (dist < radius) {
              const force = (1 - dist / radius) * 1250;
              g.vx += ((dx / dist) * force - (dy / dist) * force * 0.28) * dt;
              g.vy += ((dy / dist) * force + (dx / dist) * force * 0.28) * dt;
              g.vr += (Math.random() - 0.5) * 80 * dt;
            }
          }
          g.vx += (-stiffness * g.x - damping * g.vx) * dt;
          g.vy += (-stiffness * g.y - damping * g.vy) * dt;
          g.vr += (-stiffness * 0.75 * g.rot - damping * 1.15 * g.vr) * dt;
          g.x += g.vx * dt;
          g.y += g.vy * dt;
          g.rot += g.vr * dt;
          const disp = Math.hypot(g.x, g.y);
          if (disp > 34) {
            const ratio = 34 / disp;
            g.x *= ratio;
            g.y *= ratio;
          }
          g.rot = clamp(g.rot, -28, 28);
          if (
            Math.abs(g.x) + Math.abs(g.y) + Math.abs(g.vx) + Math.abs(g.vy) +
            Math.abs(g.rot) + Math.abs(g.vr) > 0.08
          ) {
            moving = true;
          }
          g.el.style.transform = `translate3d(${g.x.toFixed(2)}px, ${g.y.toFixed(2)}px, 0) rotate(${g.rot.toFixed(2)}deg)`;
        }
        if (!entry.pointerActive && !moving) settleEntry(entry);
      }
      if (activeSet.size) rafId = window.requestAnimationFrame(tick);
      else lastTs = 0;
    };

    const burst = (entry, rect, clientX, clientY, strong) => {
      if (reducedMotion.matches) return;
      const px = clientX - rect.left;
      const py = clientY - rect.top;
      const radius = strong ? 170 : 105;
      for (const g of entry.glyphs) {
        const dx = g.cx - px;
        const dy = g.cy - py;
        const dist = Math.hypot(dx, dy) || 1;
        if (dist < radius) {
          const force = (1 - dist / radius) * (strong ? 360 : 160);
          g.vx += (dx / dist) * force + (Math.random() - 0.5) * force * 0.5;
          g.vy += (dy / dist) * force + (Math.random() - 0.5) * force * 0.5;
          g.vr += (Math.random() - 0.5) * force * 1.4;
        }
      }
    };

    entries.forEach((entry) => {
      const p = entry.p;
      p.addEventListener(
        "pointermove",
        (event) => {
          if (reducedMotion.matches) return;
          const rect = p.getBoundingClientRect();
          entry.px = event.clientX - rect.left;
          entry.py = event.clientY - rect.top;
          entry.pointerActive = true;
          entry.entered = true;
          wake(entry);
        },
        { passive: true }
      );
      p.addEventListener("pointerleave", () => {
        entry.pointerActive = false;
        if (entry.active) wake(entry);
      });
      p.addEventListener(
        "pointerdown",
        (event) => {
          if (reducedMotion.matches) return;
          if (event.target.closest("a, button")) return;
          const rect = p.getBoundingClientRect();
          entry.px = event.clientX - rect.left;
          entry.py = event.clientY - rect.top;
          entry.pointerActive = true;
          entry.entered = true;
          burst(entry, rect, event.clientX, event.clientY, true);
          wake(entry);
        },
        { passive: true }
      );

      if ("IntersectionObserver" in window) {
        const observer = new IntersectionObserver(
          (records) => {
            records.forEach((record) => {
              if (!record.isIntersecting || entry.entered || reducedMotion.matches) return;
              entry.entered = true;
              for (const g of entry.glyphs) {
                const angle = Math.random() * Math.PI * 2;
                const mag = 6 + Math.random() * 8;
                g.x = Math.cos(angle) * mag;
                g.y = Math.sin(angle) * mag * 0.7;
                g.vx = (Math.random() - 0.5) * 45;
                g.vy = (Math.random() - 0.5) * 45;
                g.rot = (Math.random() - 0.5) * 8;
                g.vr = (Math.random() - 0.5) * 55;
              }
              wake(entry);
              observer.disconnect();
            });
          },
          { threshold: 0.25 }
        );
        observer.observe(p);
      } else {
        entry.entered = true;
      }

      measure(entry);
      if ("ResizeObserver" in window) {
        let resizeTimer = 0;
        const observer = new ResizeObserver(() => {
          window.clearTimeout(resizeTimer);
          resizeTimer = window.setTimeout(() => {
            if (activeSet.has(entry)) settleEntry(entry);
            measure(entry);
          }, 80);
        });
        observer.observe(p);
      }
    });

    const visibleParagraphs = new Set();
    let colorRaf = 0;
    let colorLast = 0;
    let hueTime = 0;
    const colorTick = (ts) => {
      colorRaf = 0;
      if (reducedMotion.matches || document.hidden || !visibleParagraphs.size) return;
      if (ts - colorLast < 50) {
        colorRaf = window.requestAnimationFrame(colorTick);
        return;
      }
      const dt = Math.min(0.1, colorLast ? (ts - colorLast) / 1000 : 0.05);
      colorLast = ts;
      hueTime += dt;
      for (const entry of visibleParagraphs) {
        const baseHue = 205 + 30 * Math.sin(hueTime * 0.9 + entry.entryIndex * 0.9);
        entry.p.style.setProperty("--glyph-hue", baseHue.toFixed(1));
      }
      colorRaf = window.requestAnimationFrame(colorTick);
    };
    const startColor = () => {
      if (colorRaf || reducedMotion.matches || document.hidden || !visibleParagraphs.size) return;
      colorLast = 0;
      colorRaf = window.requestAnimationFrame(colorTick);
    };
    if ("IntersectionObserver" in window) {
      const colorObserver = new IntersectionObserver(
        (records) => {
          records.forEach((record) => {
            const entry = entries.find((item) => item.p === record.target);
            if (!entry) return;
            if (record.isIntersecting) {
              visibleParagraphs.add(entry);
              entry.p.style.setProperty("--glyph-hue", "205");
              startColor();
            } else {
              visibleParagraphs.delete(entry);
            }
          });
        },
        { threshold: 0 }
      );
      entries.forEach((entry) => colorObserver.observe(entry.p));
    } else {
      entries.forEach((entry) => {
        visibleParagraphs.add(entry);
        entry.p.style.setProperty("--glyph-hue", "205");
      });
      startColor();
    }

    document.fonts?.ready
      .then(() => {
        entries.forEach((entry) => {
          if (!entry.active) measure(entry);
        });
      })
      .catch(() => {});
    window.addEventListener("resize", () => {
      entries.forEach((entry) => {
        if (activeSet.has(entry)) settleEntry(entry);
        measure(entry);
      });
    });
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        if (colorRaf) {
          window.cancelAnimationFrame(colorRaf);
          colorRaf = 0;
        }
      } else if (visibleParagraphs.size) {
        startColor();
      }
    });
    reducedMotion.addEventListener?.("change", (event) => {
      if (!event.matches) return;
      if (rafId) {
        window.cancelAnimationFrame(rafId);
        rafId = 0;
      }
      if (colorRaf) {
        window.cancelAnimationFrame(colorRaf);
        colorRaf = 0;
      }
      entries.forEach(settleEntry);
    });
  };

  try {
    if (!initHeroFluid()) {
      const oldCanvas = $("[data-hero-field]");
      if (oldCanvas) {
        const freshCanvas = oldCanvas.cloneNode(false);
        oldCanvas.replaceWith(freshCanvas);
        initHeroDither(freshCanvas);
      }
    }
  } catch {
    /* Canvas field is decorative; the page remains fully usable. */
  }
  try {
    initPuddleField();
  } catch {}
  try {
    initConstellationField();
  } catch {}
  try {
    initFooterNeon();
  } catch {}
  try {
    initVoronoiGlass();
  } catch {}
  try {
    initFeatureSpinners();
  } catch {}
  try {
    initGlyphSwarm();
  } catch {}

  /* ─── Current year ────────────────────────────────────────────────── */
  $$("[data-year]").forEach((el) => {
    el.textContent = String(new Date().getFullYear());
  });
})();

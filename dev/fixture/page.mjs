export function installReadiness() {
  let pending = 0;
  let wake;
  const changed = () => wake?.();
  function completed() {
    pending--;
    changed();
  }
  const fetch = window.fetch;
  window.fetch = async function (...args) {
    pending++;
    try {
      return await fetch.apply(this, args);
    } finally {
      completed();
    }
  };
  const send = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function (...args) {
    const done = () => {
      this.removeEventListener("loadend", done);
      completed();
    };
    this.addEventListener("loadend", done);
    pending++;
    try {
      return send.apply(this, args);
    } catch (error) {
      done();
      throw error;
    }
  };
  window.__proofIdle = () =>
    new Promise((resolve) => {
      let timer;
      const observer = new MutationObserver(changed);
      observer.observe(document, {
        subtree: true,
        childList: true,
        characterData: true,
        attributes: true,
      });
      document.addEventListener("scroll", changed, true);
      function finish() {
        clearTimeout(timer);
        clearTimeout(limit);
        observer.disconnect();
        document.removeEventListener("scroll", changed, true);
        wake = undefined;
        resolve();
      }
      const limit = setTimeout(finish, 2000);
      wake = () => {
        clearTimeout(timer);
        if (!pending)
          timer = setTimeout(() => {
            if (!pending) finish();
          }, 90);
      };
      changed();
    });
}

// MapLibre asks workers for vector tiles, outside the page's fetch and XHR hooks.
export function installMapReadiness() {
  const post = Worker.prototype.postMessage;
  const workers = new WeakSet();
  const pending = new Set();
  let loaded = 0;
  let changed = 0;
  let failed = false;
  Worker.prototype.postMessage = function (message, ...args) {
    const url = message?.data?.request?.url;
    if (typeof url === "string" && url.includes("/VectorTileServer/tile/")) {
      if (!workers.has(this)) {
        workers.add(this);
        this.addEventListener("message", ({ data }) => {
          if (data?.type !== "<response>" || !pending.delete(data.id)) return;
          changed = performance.now();
          if (data.error) failed = true;
          else loaded++;
        });
      }
      pending.add(message.id);
    } else if (message?.type === "<cancel>") pending.delete(message.id);
    return post.call(this, message, ...args);
  };
  window.__proofMapReady = () => {
    if (failed) throw Error("ArcGIS tile failed to load");
    return loaded && !pending.size && performance.now() - changed > 250;
  };
}

// Serialized into the WebKit page. Plan values are data, including selectors and text.
export async function prepare(
  { steps, waitFor, clip, settleMs, waitUntilGone, rejectIfVisible, images },
  start = 0,
) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const settle = (ms) => (ms === "auto" ? window.__proofIdle() : pause(ms));
  const roles = {
    heading: "h1,h2,h3,h4,h5,h6",
    button: "button,input[type=submit]",
    link: "a[href]",
    textbox: "input:not([type]),input[type=text],input[type=email],textarea",
    checkbox: "input[type=checkbox]",
    tab: "[role=tab]",
  };
  function locate(spec) {
    if (typeof spec === "string") spec = { selector: spec };
    const role = spec.role;
    const query =
      spec.selector ??
      (role
        ? [roles[role], '[role="' + CSS.escape(role) + '"]'].filter(Boolean).join(",")
        : spec.testId
          ? '[data-testid="' + CSS.escape(spec.testId) + '"]'
          : spec.label || spec.placeholder
            ? "input,textarea,select"
            : "*");
    const text = spec.text ?? spec.name ?? spec.label ?? spec.placeholder;
    if (!text && query === "*") throw Error("Unsupported locator");
    const matches = (el) => {
      if (!text) return true;
      const value = spec.placeholder
        ? el.placeholder
        : spec.label
          ? el.labels?.[0]?.innerText
          : (role && el.getAttribute("aria-label")) || el.textContent;
      const normalized = value?.replace(/\s+/g, " ").trim();
      return spec.exact
        ? normalized === text
        : normalized?.toLowerCase().includes(text.toLowerCase());
    };
    const candidates = Array.from(document.querySelectorAll(query)).filter(
      (el) =>
        matches(el) && el.getClientRects().length && getComputedStyle(el).visibility === "visible",
    );
    return spec.text
      ? candidates.find((el) => !candidates.some((other) => other !== el && el.contains(other)))
      : candidates[0];
  }
  async function find(spec, optional = false) {
    const until = performance.now() + (spec.timeout ?? (optional ? 250 : 4000));
    do {
      const el = locate(spec);
      if (el) return el;
      await pause(20);
    } while (performance.now() < until);
    if (optional) return null;
    throw Error("Missing " + JSON.stringify(spec));
  }
  for (let i = start; i < steps.length; i++) {
    const [[action, value]] = Object.entries(steps[i]);
    if (action === "goto") return () => ({ reloadAt: i + 1 });
    if (action === "evaluate") {
      await window.eval(value);
      continue;
    }
    if (action === "press") {
      const target = document.activeElement;
      const key = { key: value, code: value, bubbles: true, cancelable: true };
      if (target.dispatchEvent(new KeyboardEvent("keydown", key))) {
        if (target instanceof HTMLButtonElement) target.click();
        else if (target instanceof HTMLInputElement) target.form?.requestSubmit();
      }
      target.dispatchEvent(new KeyboardEvent("keyup", key));
      continue;
    }
    if (action === "wait") {
      await settle(value);
      continue;
    }
    const el = await find(value, action === "clickIfVisible");
    if (!el) continue;

    if (action === "focus" || action === "fill") el.focus();
    if (action === "hover") {
      el.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
      const rect = el.getBoundingClientRect();
      const x = (Math.max(0, rect.left) + Math.min(innerWidth, rect.right)) / 2;
      const y = (Math.max(0, rect.top) + Math.min(innerHeight, rect.bottom)) / 2;
      if (!el.contains(document.elementFromPoint(x, y))) throw Error("Hover target obscured");
      await window.webkit.messageHandlers.proofPointer.postMessage([x, y]);
      const until = performance.now() + 500;
      while (!el.matches(":hover")) {
        if (performance.now() > until) throw Error("Pointer missed " + JSON.stringify(value));
        await pause(16);
      }
    }
    if (action === "click" || action === "clickIfVisible") el.click();
    if (action === "scrollTo") {
      const { top, left } = value;
      if (top === undefined && left === undefined) {
        el.scrollIntoView({ block: "center", behavior: "instant" });
      } else {
        for (const [offset, range] of [
          [top, el.scrollHeight - el.clientHeight],
          [left, el.scrollWidth - el.clientWidth],
        ]) {
          if (
            offset !== undefined &&
            (!Number.isFinite(offset) || range <= 0 || offset < 0 || offset > range)
          )
            throw Error("Invalid scroll offset for " + JSON.stringify(value));
        }
        el.scrollTo({ top, left, behavior: "instant" });
      }
    }
    if (action === "fill") {
      const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set;
      setter.call(el, value.value);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    }
  }
  await find(waitFor);
  if (window.__proofMapReady && locate(".maplibregl-canvas")) {
    const until = performance.now() + 8000;
    while (!window.__proofMapReady()) {
      if (performance.now() > until) throw Error("ArcGIS tiles did not finish loading");
      await pause(40);
    }
  }
  if (settleMs || steps.length) await settle(settleMs ?? 32);
  const deadline = performance.now() + 4000;
  while (waitUntilGone && locate(waitUntilGone)) {
    if (performance.now() > deadline) throw Error("Loading indicator is still visible");
    await pause(20);
  }
  await Promise.all(
    [...document.images]
      .filter((el) => el.src && el.getClientRects().length)
      .map(async (el) => {
        const replacement = images?.[el.src];
        if (replacement) {
          if (!replacement.startsWith("data:image/")) throw Error("Expected an image data URL");
          el.src = replacement;
        }
        try {
          await el.decode();
        } catch {
          throw Error("Image failed to load: " + new URL(el.src).pathname.slice(0, 120));
        }
      }),
  );
  return async () => {
    if (!locate(waitFor)) throw Error("Expected state disappeared");
    for (const spec of rejectIfVisible ?? []) {
      if (locate(spec)) throw Error("Unexpected overlay " + JSON.stringify(spec));
    }
    for (const animation of document.getAnimations()) {
      const timing = animation.effect?.getComputedTiming();
      if (timing?.iterations === Infinity && animation.playState === "running") {
        animation.pause();
        animation.currentTime = timing.delay + timing.duration * 0.4;
      }
    }
    if (!clip) return "ready";
    if (Number.isFinite(clip.x)) return clip;
    const first = await find(clip);
    const bounds = first.getBoundingClientRect();
    if (bounds.bottom <= 0 || bounds.top >= innerHeight)
      first.scrollIntoView({ block: "center", behavior: "instant" });
    const elements = [first, ...(await Promise.all((clip.also ?? []).map((spec) => find(spec))))];
    const boxes = elements.map((el) => el.getBoundingClientRect());
    const pad = clip.pad ?? 16;
    const x = Math.max(0, Math.min(...boxes.map((b) => b.left)) - pad);
    const y = Math.max(0, Math.min(...boxes.map((b) => b.top)) - pad);
    return {
      x,
      y,
      width: Math.max(...boxes.map((b) => b.right)) + pad - x,
      height: Math.max(...boxes.map((b) => b.bottom)) + pad - y,
    };
  };
}

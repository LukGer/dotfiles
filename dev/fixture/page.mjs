// Serialized into the WebKit page. Plan values are data, including selectors and text.
export async function prepare({ steps, waitFor, clip, settleMs, waitUntilGone, images }) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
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
  async function find(spec) {
    const until = performance.now() + 4000;
    do {
      const el = locate(spec);
      if (el) return el;
      await pause(20);
    } while (performance.now() < until);
    throw Error("Missing " + JSON.stringify(spec));
  }
  for (const step of steps) {
    const [[action, value]] = Object.entries(step);
    if (action === "wait") {
      await pause(value);
      continue;
    }
    const el = await find(value);
    if (action === "click") el.click();
    if (action === "scrollTo") el.scrollIntoView({ block: "center" });
    if (action === "fill") {
      const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set;
      setter.call(el, value.value);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    }
  }
  await find(waitFor);
  if (settleMs || steps.length) await pause(settleMs ?? 32);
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
    const elements = [first, ...(await Promise.all((clip.also ?? []).map(find)))];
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

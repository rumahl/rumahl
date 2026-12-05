/*
 * Nordpol · theme code.
 *
 * Everything lives on the two layers the SDK hands a theme: a snowbound polar
 * scene behind the windows and a thin snowfall / stardust overlay above them.
 * The scene is deterministic, so changing a theme option does not reshuffle the
 * stars or the forest. Only the scene's own art is built here; the shell and its
 * apps stay untouched.
 *
 * The code also owns the living parts of the theme: the daily greeting, a soft
 * parallax between the scene layers, rare aurora / snow-gust / shooting-star
 * moments, and an optional bell that only rings after the user has interacted
 * with the page (browser audio policy).
 */

const DEFAULT_SEED = 0x0c1e25;
const DAY = 86_400_000;

/** Small deterministic PRNG so every activation draws the same village. */
function random(seed) {
  let value = seed >>> 0;
  return () => {
    value += 0x6d2b79f5;
    let t = value;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function pick(rng, list) {
  return list[Math.floor(rng() * list.length)];
}

/** The greeting is CSS `content`, so it has to be a quoted CSS string. */
function greetingFor(now, german) {
  const month = now.getMonth();
  const date = now.getDate();
  if (month === 11 && date === 24) return german ? "HEUTE IST WEIHNACHTEN" : "CHRISTMAS IS HERE";
  if ((month === 11 && (date === 25 || date === 26)) || (month === 0 && date <= 6)) {
    return german ? "FROHE WEIHNACHTEN" : "MERRY CHRISTMAS";
  }
  const today = new Date(now.getFullYear(), month, date);
  let next = new Date(now.getFullYear(), 11, 24);
  if (today > next) next = new Date(now.getFullYear() + 1, 11, 24);
  const days = Math.max(1, Math.ceil((next.getTime() - today.getTime()) / DAY));
  if (german) return `NOCH ${days} ${days === 1 ? "TAG" : "TAGE"} BIS WEIHNACHTEN`;
  return `${days} ${days === 1 ? "DAY" : "DAYS"} UNTIL CHRISTMAS`;
}

export default function activate(api) {
  const { root, background, overlay, state } = api;
  const rng = random(DEFAULT_SEED);
  const tokens = state.tokens;
  const animated = state.animations;
  const snow = Math.min(100, Math.max(0, Number.parseFloat(tokens["effect.snow"] ?? "72") || 0));
  const aurora = tokens["effect.aurora"] !== "0";
  const lights = tokens["effect.lights"] !== "0";
  const sparkle = tokens["effect.sparkle"] !== "0";
  const bells = tokens["effect.bells"] !== "0";
  const german = () => (document.documentElement.lang || navigator.language || "de").toLowerCase().startsWith("de");

  const nodes = [];
  const timers = new Set();
  const listeners = [];
  let parallaxFrame = 0;

  const add = (parent, tag, className) => {
    const element = document.createElement(tag);
    if (className) element.className = className;
    element.setAttribute("aria-hidden", "true");
    parent.append(element);
    nodes.push(element);
    return element;
  };

  const drop = (element) => {
    element.remove();
    const index = nodes.indexOf(element);
    if (index >= 0) nodes.splice(index, 1);
  };

  const later = (fn, ms) => {
    const id = window.setTimeout(() => {
      timers.delete(id);
      fn();
    }, ms);
    timers.add(id);
    return id;
  };

  const listen = (target, type, handler, options) => {
    target.addEventListener(type, handler, options);
    listeners.push(() => target.removeEventListener(type, handler, options));
  };

  /* ---- the polar scene -------------------------------------------------- */
  const scene = add(background, "div", "xmas-scene");
  scene.dataset.lights = lights ? "on" : "off";
  scene.dataset.aurora = aurora ? "on" : "off";
  root.dataset.xmasLights = lights ? "on" : "off";
  root.dataset.xmasAurora = aurora ? "on" : "off";

  if (aurora) {
    const curtain = add(scene, "div", "xmas-aurora");
    for (let index = 0; index < 3; index += 1) add(curtain, "i");
  }

  const stars = add(scene, "div", "xmas-stars");
  const starCount = 86;
  for (let index = 0; index < starCount; index += 1) {
    const star = add(stars, "i");
    star.style.left = `${(rng() * 100).toFixed(2)}%`;
    star.style.top = `${(rng() * 57).toFixed(2)}%`;
    star.style.setProperty("--s", `${(0.7 + rng() * 1.9).toFixed(2)}px`);
    star.style.setProperty("--tw", `${(3.2 + rng() * 6.8).toFixed(2)}s`);
    star.style.setProperty("--delay", `${(-rng() * 9).toFixed(2)}s`);
    star.style.setProperty("--o", (0.26 + rng() * 0.6).toFixed(2));
  }

  const moonglow = add(scene, "div", "xmas-moon");
  add(moonglow, "i", "xmas-moon__halo");
  add(moonglow, "i", "xmas-moon__disc");
  add(moonglow, "i", "xmas-moon__cloud");

  add(scene, "span", "xmas-shoot xmas-shoot--a");
  add(scene, "span", "xmas-shoot xmas-shoot--b");

  const mountains = add(scene, "div", "xmas-mountains");
  add(mountains, "i", "xmas-mountain xmas-mountain--far");
  add(mountains, "i", "xmas-mountain xmas-mountain--mid");
  add(mountains, "i", "xmas-mountain xmas-mountain--near");

  /* A dense belt of pines; the ones at the edges are hazy and the middle is
     dark and sharp, which gives the wallpaper the depth of a real valley. */
  const forest = add(scene, "div", "xmas-forest");
  const treeCount = 54;
  for (let index = 0; index < treeCount; index += 1) {
    const edge = Math.abs(index / (treeCount - 1) - 0.5) * 2;
    const height = 52 + rng() * 120 + (1 - edge) * 34;
    const width = height * (0.42 + rng() * 0.18);
    const tree = add(forest, "span", "xmas-tree");
    tree.style.setProperty("--x", `${(rng() * 102 - 1).toFixed(2)}%`);
    tree.style.setProperty("--h", `${height.toFixed(1)}px`);
    tree.style.setProperty("--w", `${width.toFixed(1)}px`);
    tree.style.setProperty("--o", (0.35 + rng() * 0.55).toFixed(2));
    tree.style.setProperty("--blur", `${(edge * 1.2 + rng() * 0.45).toFixed(2)}px`);
    tree.style.setProperty("--delay", `${(-rng() * 5).toFixed(2)}s`);
    for (let tier = 0; tier < 3; tier += 1) add(tree, "b", `xmas-tree__tier xmas-tree__tier--${tier}`);
  }

  const ground = add(scene, "div", "xmas-ground");
  add(ground, "i", "xmas-ground__drift xmas-ground__drift--a");
  add(ground, "i", "xmas-ground__drift xmas-ground__drift--b");
  add(ground, "i", "xmas-ground__spark");
  add(ground, "i", "xmas-ground__spark xmas-ground__spark--b");

  /* The village tree: three fir tiers, a hand-painted star and a spiral of
     warm bulbs. It is intentionally asymmetric so it still reads as a tree in
     the animation-off state. */
  const hero = add(scene, "div", "xmas-hero-tree");
  add(hero, "i", "xmas-hero-tree__glow");
  add(hero, "i", "xmas-hero-tree__tier xmas-hero-tree__tier--0");
  add(hero, "i", "xmas-hero-tree__tier xmas-hero-tree__tier--1");
  add(hero, "i", "xmas-hero-tree__tier xmas-hero-tree__tier--2");
  add(hero, "i", "xmas-hero-tree__trunk");
  add(hero, "i", "xmas-hero-tree__lights");
  add(hero, "i", "xmas-hero-tree__ornaments");
  add(hero, "i", "xmas-hero-tree__star");
  add(hero, "i", "xmas-hero-tree__snow");

  /* A cabin with two candles in the window and a thin thread of smoke. */
  const cabin = add(scene, "div", "xmas-cabin");
  const smoke = add(cabin, "i", "xmas-cabin__smoke");
  add(smoke, "b");
  add(smoke, "b");
  add(smoke, "b");
  add(cabin, "i", "xmas-cabin__glow");
  add(cabin, "i", "xmas-cabin__chimney");
  add(cabin, "i", "xmas-cabin__body");
  add(cabin, "i", "xmas-cabin__roof");
  add(cabin, "i", "xmas-cabin__window xmas-cabin__window--a");
  add(cabin, "i", "xmas-cabin__window xmas-cabin__window--b");
  add(cabin, "i", "xmas-cabin__door");
  add(cabin, "i", "xmas-cabin__fence");

  const snowfield = add(scene, "div", "xmas-snowfield");
  snowfield.dataset.animated = animated ? "true" : "false";
  const flakeCount = snow <= 0 ? 0 : Math.round(8 + snow * 0.96);
  for (let index = 0; index < flakeCount; index += 1) {
    const flake = add(snowfield, "i", "xmas-flake");
    flake.style.setProperty("--x", `${(rng() * 100).toFixed(2)}%`);
    flake.style.setProperty("--y", `${(rng() * 96).toFixed(2)}%`);
    flake.style.setProperty("--s", `${(1 + rng() * 2.7).toFixed(2)}px`);
    flake.style.setProperty("--dur", `${(9 + rng() * 17).toFixed(2)}s`);
    flake.style.setProperty("--delay", `${(-rng() * 26).toFixed(2)}s`);
    flake.style.setProperty("--drift", `${(rng() * 70 - 35).toFixed(1)}px`);
    flake.style.setProperty("--o", (0.34 + rng() * 0.56).toFixed(2));
    flake.style.setProperty("--blur", `${(rng() * 0.35).toFixed(2)}px`);
  }

  /* ---- the air in front of the glass ----------------------------------- */
  const front = add(overlay, "div", "xmas-front");
  const gust = add(front, "div", "xmas-gust");
  gust.setAttribute("aria-hidden", "true");
  const frontCount = snow <= 0 ? 0 : Math.max(3, Math.round(snow * 0.18));
  if (animated && frontCount > 0) {
    const frontSnow = add(front, "div", "xmas-front__snow");
    for (let index = 0; index < frontCount; index += 1) {
      const flake = add(frontSnow, "i", "xmas-flake xmas-flake--front");
      flake.style.setProperty("--x", `${(rng() * 100).toFixed(2)}%`);
      flake.style.setProperty("--y", `${(rng() * 100).toFixed(2)}%`);
      flake.style.setProperty("--s", `${(4 + rng() * 8).toFixed(2)}px`);
      flake.style.setProperty("--dur", `${(17 + rng() * 22).toFixed(2)}s`);
      flake.style.setProperty("--delay", `${(-rng() * 30).toFixed(2)}s`);
      flake.style.setProperty("--drift", `${(rng() * 160 - 80).toFixed(1)}px`);
      flake.style.setProperty("--o", (0.08 + rng() * 0.18).toFixed(2));
      flake.style.setProperty("--blur", `${(1.5 + rng() * 2.4).toFixed(2)}px`);
    }
  }

  /* ---- live greeting ---------------------------------------------------- */
  /* CSS owns the golden line; the code only supplies the seasonal words, so
     the caption follows the account language and the actual calendar. */
  const refreshGreeting = () => {
    const text = greetingFor(new Date(), german());
    root.style.setProperty("--xmas-greeting", JSON.stringify(text));
  };
  const tickGreeting = () => {
    refreshGreeting();
    later(tickGreeting, 3_600_000);
  };
  tickGreeting();

  /* The shell changes <html lang> when the account language changes. */
  const languageObserver = new MutationObserver(refreshGreeting);
  languageObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["lang"] });

  /* ---- soft bell -------------------------------------------------------- */
  /* Browsers only allow audio after a gesture. Arm the context on the first
     pointer or key press; until then the theme is completely silent. */
  let audio = null;
  let audioArmed = false;
  const unlockAudio = () => {
    if (audioArmed) return;
    audioArmed = true;
    try {
      audio = new AudioContext();
      void audio.resume().catch(() => undefined);
    } catch {
      audio = null;
    }
  };
  if (bells) {
    listen(window, "pointerdown", unlockAudio, { once: true, passive: true });
    listen(window, "keydown", unlockAudio, { once: true });
  }

  const chime = () => {
    if (!audio || audio.state !== "running") return;
    try {
      const now = audio.currentTime;
      [1046.502, 1318.510, 1567.982].forEach((frequency, index) => {
        const tone = audio.createOscillator();
        const gain = audio.createGain();
        tone.type = "sine";
        tone.frequency.setValueAtTime(frequency, now + index * 0.09);
        gain.gain.setValueAtTime(0.0001, now + index * 0.09);
        gain.gain.exponentialRampToValueAtTime(0.045, now + index * 0.09 + 0.02);
        gain.gain.exponentialRampToValueAtTime(0.0001, now + index * 0.09 + 1.55);
        tone.connect(gain).connect(audio.destination);
        tone.start(now + index * 0.09);
        tone.stop(now + index * 0.09 + 1.6);
      });
    } catch {
      /* sound is optional */
    }
  };

  /* ---- parallax and stardust ------------------------------------------- */
  if (animated) {
    let tiltX = 0;
    let tiltY = 0;
    let lastDust = 0;

    const applyParallax = () => {
      parallaxFrame = 0;
      root.style.setProperty("--xmas-tilt-x", `${tiltX.toFixed(1)}px`);
      root.style.setProperty("--xmas-tilt-y", `${tiltY.toFixed(1)}px`);
    };

    const trail = (event) => {
      if (event.pointerType === "touch") return;
      tiltX = (event.clientX / Math.max(1, window.innerWidth) - 0.5) * 22;
      tiltY = (event.clientY / Math.max(1, window.innerHeight) - 0.5) * 12;
      if (!parallaxFrame) parallaxFrame = requestAnimationFrame(applyParallax);

      if (!sparkle) return;
      const now = performance.now();
      if (now - lastDust < 42) return;
      lastDust = now;
      const star = add(front, "span", "xmas-dust");
      star.style.left = `${event.clientX}px`;
      star.style.top = `${event.clientY}px`;
      star.style.setProperty("--dx", `${(rng() * 34 - 17).toFixed(1)}px`);
      star.style.setProperty("--dy", `${(rng() * -26 - 8).toFixed(1)}px`);
      star.style.setProperty("--rot", `${(rng() * 160 - 80).toFixed(0)}deg`);
      star.style.setProperty("--size", `${(3 + rng() * 5).toFixed(1)}px`);
      star.style.setProperty("--tone", pick(rng, ["#fff4cf", "#f3c969", "#ffcf9e"]));
      later(() => drop(star), 1050);
    };

    listen(window, "pointermove", trail, { passive: true });
    listen(window, "blur", () => {
      tiltX = 0;
      tiltY = 0;
      if (!parallaxFrame) parallaxFrame = requestAnimationFrame(applyParallax);
    });

    /* Clicking empty wallpaper releases a tiny handful of snow. Controls,
       windows and the dock are explicitly excluded. */
    if (sparkle) {
      listen(window, "pointerdown", (event) => {
        const target = event.target;
        if (!(target instanceof Element)) return;
        if (target.closest("button, a, input, textarea, select, [role='button'], .shell-window, .menubar, .os-dock")) return;
        if (!target.closest(".desktop-home, .launcher-home, .launcher-workspace")) return;
        const puffs = 6 + Math.floor(rng() * 4);
        for (let index = 0; index < puffs; index += 1) {
          const puff = add(front, "span", "xmas-puff");
          const angle = rng() * Math.PI * 2;
          const distance = 18 + rng() * 56;
          puff.style.left = `${event.clientX}px`;
          puff.style.top = `${event.clientY}px`;
          puff.style.setProperty("--size", `${(2.5 + rng() * 5).toFixed(1)}px`);
          puff.style.setProperty("--px", `${(Math.cos(angle) * distance).toFixed(1)}px`);
          puff.style.setProperty("--py", `${(Math.sin(angle) * distance - 20).toFixed(1)}px`);
          puff.style.setProperty("--delay", `${(rng() * 80).toFixed(0)}ms`);
          puff.style.setProperty("--tone", pick(rng, ["#fffaf0", "#dcf4f0", "#f3c969"]));
          later(() => drop(puff), 1100);
        }
      }, { passive: true });
    }

    /* ---- rare wonders -------------------------------------------------- */
    const wonders = [];
    if (aurora) wonders.push("aurora");
    if (snow > 0) wonders.push("gust");
    wonders.push("wish");

    const clearWonder = () => {
      delete root.dataset.xmasEvent;
    };

    const fireWonder = () => {
      const wonder = pick(rng, wonders);
      clearWonder();
      root.dataset.xmasEvent = wonder;
      if (wonder === "wish") {
        const wish = add(scene, "span", "xmas-wish");
        wish.style.left = `${(8 + rng() * 64).toFixed(1)}%`;
        wish.style.top = `${(7 + rng() * 31).toFixed(1)}%`;
        wish.style.setProperty("--wx", `${(19 + rng() * 22).toFixed(1)}vw`);
        wish.style.setProperty("--wy", `${(10 + rng() * 12).toFixed(1)}vh`);
        wish.style.setProperty("--rot", `${(14 + rng() * 18).toFixed(0)}deg`);
        later(() => drop(wish), 2800);
        chime();
      }
      later(clearWonder, wonder === "aurora" ? 6000 : wonder === "gust" ? 4400 : 2800);
    };

    const scheduleWonder = () => {
      later(() => {
        if (document.visibilityState === "visible") fireWonder();
        scheduleWonder();
      }, 34_000 + rng() * 58_000);
    };

    if (wonders.length) scheduleWonder();
  }

  /* ---- teardown --------------------------------------------------------- */
  return () => {
    if (parallaxFrame) window.cancelAnimationFrame(parallaxFrame);
    languageObserver.disconnect();
    for (const id of timers) window.clearTimeout(id);
    timers.clear();
    for (const remove of listeners) remove();
    for (const node of nodes) node.remove();
    if (audio) {
      try {
        void audio.close();
      } catch {
        /* already closed */
      }
    }
    root.style.removeProperty("--xmas-greeting");
    root.style.removeProperty("--xmas-tilt-x");
    root.style.removeProperty("--xmas-tilt-y");
    delete root.dataset.xmasLights;
    delete root.dataset.xmasAurora;
    delete root.dataset.xmasEvent;
  };
}

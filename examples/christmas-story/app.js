/* Winterhain — the story website.
 *
 * Static, dependency-free, privacy-friendly. The daily unlock is based on the
 * 1st–24th December of the 2026 story season; after Christmas Eve all chapters
 * stay open. Add ?preview=1 to read everything before the season starts.
 */
(() => {
  "use strict";

  const story = window.WINTERHAIN_STORY;
  if (!story) return;

  const SEASON_YEAR = 2026;
  const DAY = 86_400_000;
  const MONTHS = [
    "Januar", "Februar", "März", "April", "Mai", "Juni",
    "Juli", "August", "September", "Oktober", "November", "Dezember"
  ];
  const params = new URLSearchParams(window.location.search);
  const preview = params.get("preview") === "1";
  const now = new Date();
  const seasonStart = new Date(SEASON_YEAR, 11, 1);
  const seasonEnd = new Date(SEASON_YEAR, 11, 25);
  const allOpen = preview || now >= seasonEnd;
  const inSeason = now >= seasonStart && now < seasonEnd;
  const todayDay = inSeason ? Math.min(now.getDate(), 24) : 0;
  const readKey = "winterhain.read.v1";
  const readDays = readReadDays();
  const reduceMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;

  const byId = new Map(story.characters.map((character) => [character.id, character]));
  const byDay = new Map(story.chapters.map((chapter) => [chapter.day, chapter]));

  function pad(value) {
    return String(value).padStart(2, "0");
  }

  function formatDate(day) {
    return `${day}. ${MONTHS[11]}`;
  }

  function dateFor(day) {
    return new Date(SEASON_YEAR, 11, day);
  }

  function isUnlocked(day) {
    if (preview) return true;
    if (now >= seasonEnd) return true;
    return now >= dateFor(day);
  }

  function daysUntilStart() {
    const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate());
    return Math.max(0, Math.ceil((seasonStart.getTime() - midnight.getTime()) / DAY));
  }

  function readReadDays() {
    try {
      const value = JSON.parse(window.localStorage.getItem(readKey) || "[]");
      return new Set(Array.isArray(value) ? value.filter((day) => Number.isInteger(day) && day >= 1 && day <= 24) : []);
    } catch {
      return new Set();
    }
  }

  function markRead(day) {
    if (readDays.has(day)) return;
    readDays.add(day);
    try {
      window.localStorage.setItem(readKey, JSON.stringify([...readDays]));
    } catch {
      /* a private browser simply loses the little gold star */
    }
  }

  function withPreviewLink(href) {
    if (!preview) return href;
    if (!/\.html(?:[?#]|$)/.test(href)) return href;
    const url = new URL(href, window.location.href);
    url.searchParams.set("preview", "1");
    return url.pathname.split("/").pop() + url.search + url.hash;
  }

  function applyPreviewLinks() {
    if (!preview) return;
    document.querySelectorAll("a[href]").forEach((link) => {
      const href = link.getAttribute("href");
      if (!href || href.startsWith("#") || href.startsWith("mailto:") || href.startsWith("http") || link.closest(".preview-ribbon")) return;
      const next = withPreviewLink(href);
      if (next !== href) link.setAttribute("href", next);
    });
  }

  function addPreviewRibbon() {
    if (!preview) return;
    const url = new URL(window.location.href);
    url.searchParams.delete("preview");
    const ribbon = document.createElement("div");
    ribbon.className = "preview-ribbon";
    const label = document.createElement("span");
    const strong = document.createElement("strong");
    strong.textContent = "Vorschau";
    label.append(strong, document.createTextNode(" · alle Kapitel geöffnet"));
    const exit = document.createElement("a");
    exit.href = `${url.pathname.split("/").pop() || "index.html"}${url.search}${url.hash}`;
    exit.textContent = "Beenden";
    ribbon.append(label, exit);
    document.body.append(ribbon);
  }

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function icon(path) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    const shape = document.createElementNS(ns, "path");
    shape.setAttribute("d", path);
    svg.append(shape);
    return svg;
  }

  function characterLink(character) {
    return withPreviewLink(`characters.html#${character.id}`);
  }

  function initMenu() {
    const toggle = document.querySelector(".menu-toggle");
    const nav = document.querySelector(".site-nav");
    if (!toggle || !nav) return;
    const setOpen = (open) => {
      toggle.setAttribute("aria-expanded", String(open));
      nav.classList.toggle("is-open", open);
      const label = toggle.querySelector(".sr-only");
      if (label) label.textContent = open ? "Menü schließen" : "Menü öffnen";
    };
    toggle.addEventListener("click", () => setOpen(toggle.getAttribute("aria-expanded") !== "true"));
    nav.querySelectorAll("a").forEach((link) => link.addEventListener("click", () => setOpen(false)));
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && toggle.getAttribute("aria-expanded") === "true") {
        setOpen(false);
        toggle.focus();
      }
    });
  }

  function initHead() {
    const header = document.querySelector(".site-head");
    if (!header) return;
    const update = () => header.classList.toggle("is-scrolled", window.scrollY > 18);
    update();
    window.addEventListener("scroll", update, { passive: true });
  }

  function createSnow() {
    const target = document.querySelector("[data-snow]");
    if (!target || reduceMotion) return;
    for (let index = 0; index < 34; index += 1) {
      const flake = document.createElement("span");
      flake.className = "snowflake";
      flake.style.setProperty("--x", `${(Math.random() * 100).toFixed(2)}%`);
      flake.style.setProperty("--size", `${(1.2 + Math.random() * 3.4).toFixed(2)}px`);
      flake.style.setProperty("--o", (0.2 + Math.random() * 0.55).toFixed(2));
      flake.style.setProperty("--blur", `${(Math.random() * 0.8).toFixed(2)}px`);
      flake.style.setProperty("--drift", `${(Math.random() * 90 - 45).toFixed(1)}px`);
      flake.style.setProperty("--duration", `${(12 + Math.random() * 17).toFixed(1)}s`);
      flake.style.setProperty("--delay", `${(-Math.random() * 24).toFixed(1)}s`);
      target.append(flake);
    }
  }

  function renderPrologue() {
    const target = document.querySelector("[data-prologue]");
    if (!target) return;
    story.prologue.paragraphs.forEach((paragraph) => target.append(el("p", "", paragraph)));
  }

  function renderCharactersPreview() {
    const target = document.querySelector("[data-characters-preview]");
    if (!target) return;
    ["nika", "nikolaus", "tilda", "stille"].forEach((id) => {
      const character = byId.get(id);
      if (!character) return;
      const card = el("article", "character-mini");
      card.style.setProperty("--character-accent", character.color);
      const link = el("a", "character-mini__link");
      link.href = characterLink(character);
      const frame = el("span", "character-mini__frame");
      const image = document.createElement("img");
      image.src = character.avatar;
      image.alt = `Porträt von ${character.name}`;
      image.width = 400;
      image.height = 400;
      frame.append(image);
      const body = el("span", "character-mini__body");
      body.append(
        el("span", "character-mini__role", character.role),
        el("h3", "", character.name),
        el("p", "", character.quote)
      );
      const arrow = el("span", "character-mini__arrow", "→");
      arrow.setAttribute("aria-hidden", "true");
      body.append(arrow);
      link.append(frame, body);
      card.append(link);
      target.append(card);
    });
  }

  function renderLocations() {
    const target = document.querySelector("[data-locations]");
    if (!target) return;
    story.locations.forEach((location) => {
      const card = el("article", "location");
      const mark = el("span", "location__icon");
      mark.append(icon(location.icon));
      const copy = el("div");
      copy.append(el("h3", "", location.name), el("p", "", location.description));
      card.append(mark, copy);
      target.append(card);
    });
  }

  function updateHeroDoor() {
    const dayNode = document.querySelector("[data-hero-day]");
    if (!dayNode) return;
    const dateNode = document.querySelector("[data-hero-date]");
    const hintNode = document.querySelector("[data-hero-hint]");
    if (allOpen) {
      dayNode.textContent = "24";
      dateNode.textContent = "Alle Nächte";
      hintNode.textContent = preview ? "Vorschau geöffnet." : "Alle Nächte sind geöffnet.";
    } else if (todayDay) {
      dayNode.textContent = pad(todayDay);
      dateNode.textContent = `Heute · ${formatDate(todayDay)}`;
      hintNode.textContent = "Heute geöffnet.";
    } else {
      dayNode.textContent = "01";
      dateNode.textContent = formatDate(1);
      const days = daysUntilStart();
      hintNode.textContent = days === 1 ? "in einem Tag" : `in ${days} Tagen`;
    }
  }

  function lockMessage(day) {
    return `Dieses Türchen öffnet am ${formatDate(day)}.`;
  }

  function renderCalendar() {
    const target = document.querySelector("[data-calendar]");
    if (!target) return;
    const status = document.querySelector("[data-calendar-status]");
    const progress = document.querySelector("[data-progress]");
    const statusDefault = preview
      ? "Vorschau: Alle 24 Nächte sind geöffnet."
      : allOpen
        ? "Alle 24 Nächte sind geöffnet."
        : todayDay
          ? `Heute ist Türchen ${todayDay} geöffnet.`
          : `Das erste Türchen öffnet in ${daysUntilStart()} Tagen.`;

    if (status) {
      status.textContent = statusDefault;
      status.dataset.open = allOpen || todayDay ? "true" : "false";
    }

    for (let day = 1; day <= 24; day += 1) {
      const chapter = byDay.get(day);
      const open = isUnlocked(day);
      const read = readDays.has(day);
      const door = el("button", "door");
      door.type = "button";
      door.classList.toggle("is-open", open);
      door.classList.toggle("is-locked", !open);
      door.classList.toggle("is-read", read && open);
      door.classList.toggle("is-today", open && day === todayDay);
      if (!open) door.setAttribute("aria-disabled", "true");

      const top = el("span", "door__top");
      const doorIcon = el("span", "door__icon", open ? (read ? "✦" : "✧") : "✧");
      doorIcon.setAttribute("aria-hidden", "true");
      top.append(el("span", "door__num", pad(day)), doorIcon);
      const bottom = el("span", "door__bottom");
      if (open) {
        bottom.append(
          el("span", "door__title", chapter.title),
          el("span", "door__hint", read ? "Gelesen" : "Öffnen")
        );
      } else {
        bottom.append(el("span", "door__hint", `Öffnet am ${formatDate(day)}`));
      }
      door.append(top, bottom);

      door.addEventListener("click", () => {
        if (open) {
          window.location.href = withPreviewLink(`chapter.html?tag=${day}`);
          return;
        }
        door.classList.remove("is-shaking");
        void door.offsetWidth;
        door.classList.add("is-shaking");
        window.setTimeout(() => door.classList.remove("is-shaking"), 380);
        if (status) {
          status.textContent = lockMessage(day);
          window.setTimeout(() => { status.textContent = statusDefault; }, 2600);
        }
      });
      target.append(door);
    }

    if (progress) {
      progress.textContent = readDays.size
        ? `${readDays.size} von 24 Nächten gelesen.`
        : "Noch keine Nacht gelesen.";
    }
  }

  function initHome() {
    renderPrologue();
    renderCharactersPreview();
    renderLocations();
    renderCalendar();
    updateHeroDoor();
    createSnow();
    addPreviewRibbon();
    applyPreviewLinks();
  }

  function renderCharactersPage() {
    const target = document.querySelector("[data-character-list]");
    if (!target) return;
    story.characters.forEach((character) => {
      const card = el("article", "character-card");
      card.id = character.id;
      if (character.id === "stille") card.classList.add("character-card--wide");
      const portrait = el("div", "character-card__portrait");
      const image = document.createElement("img");
      image.src = character.avatar;
      image.alt = `Porträt von ${character.name}`;
      image.width = 400;
      image.height = 400;
      portrait.append(image);
      const body = el("div", "character-card__body");
      body.append(
        el("span", "character-card__role", character.role),
        el("h3", "", character.name),
        el("span", "character-card__age", character.age),
        el("p", "character-card__quote", `„${character.quote}“`),
        el("p", "character-card__bio", character.bio)
      );
      const traits = el("div", "character-traits");
      character.traits.forEach((trait) => traits.append(el("span", "", trait)));
      const first = el("p", "character-card__first", "Erscheint in: ");
      first.append(el("span", "", character.first));
      body.append(traits, first);
      card.append(portrait, body);
      target.append(card);
    });
    addPreviewRibbon();
    applyPreviewLinks();
  }

  function chapterMeta(chapter) {
    const meta = document.querySelector("[data-chapter-meta]");
    if (!meta) return;
    meta.append(el("span", "meta-pill", `✦ ${chapter.location}`));
    const words = chapter.paragraphs.join(" ").split(/\s+/).filter(Boolean).length;
    const minutes = Math.max(2, Math.round(words / 190));
    meta.append(el("span", "meta-pill", `≈ ${minutes} Minuten`));
    if (preview) meta.append(el("span", "meta-pill", "Vorschau"));
  }

  function chapterPeople(chapter) {
    const target = document.querySelector("[data-chapter-people]");
    if (!target) return;
    target.append(el("span", "chapter-people__title", "In dieser Nacht"));
    const list = el("div", "people-list");
    chapter.characters.forEach((id) => {
      const character = byId.get(id);
      if (!character) return;
      const link = el("a", "person-chip");
      link.href = characterLink(character);
      const image = document.createElement("img");
      image.src = character.avatar;
      image.alt = "";
      image.width = 32;
      image.height = 32;
      const copy = el("span", "person-chip__copy");
      copy.append(el("span", "person-chip__name", character.name), el("span", "person-chip__role", character.role));
      link.append(image, copy);
      list.append(link);
    });
    target.append(list);
  }

  function chapterPlace(chapter) {
    const target = document.querySelector("[data-chapter-place]");
    if (!target) return;
    target.append(el("span", "chapter-place__title", "Ort der Nacht"));
    target.append(el("strong", "", chapter.location));
    const place = story.locations.find((location) => chapter.location.includes(location.name.replace(/^(Der|Die|Das)\s/, "")));
    target.append(el("p", "", place ? place.description : "Ein Ort in Winterhain, an dem diese Nacht spielt."));
  }

  function pagerCard(chapter, direction, unlocked) {
    if (!chapter) {
      const empty = el("span", "pager-link pager-link--empty");
      return empty;
    }
    const label = direction === "prev" ? "Vorherige Nacht" : "Nächste Nacht";
    const node = el(unlocked ? "a" : "span", `pager-link${direction === "next" ? " pager-link--next" : ""}${unlocked ? "" : " pager-link--locked"}`);
    if (unlocked) {
      node.href = withPreviewLink(`chapter.html?tag=${chapter.day}`);
    }
    node.append(
      el("span", "pager-link__label", label),
      el("strong", "", unlocked ? `Türchen ${chapter.day} · ${chapter.title}` : `Türchen ${chapter.day}`),
      el("span", "", unlocked ? "Weiterlesen" : `Öffnet am ${formatDate(chapter.day)}`)
    );
    return node;
  }

  function renderChapterPage() {
    const article = document.querySelector("[data-chapter]");
    const locked = document.querySelector("[data-locked]");
    if (!article || !locked) return;

    const tag = Number.parseInt(params.get("tag") || "", 10);
    const chapter = Number.isInteger(tag) ? byDay.get(tag) : undefined;
    if (!chapter) {
      showLocked("Dieses Türchen gibt es nicht.", "Kehre zum Adventskalender zurück und wähle eine der 24 Nächte.", "", locked, article);
      addPreviewRibbon();
      applyPreviewLinks();
      return;
    }

    if (!isUnlocked(chapter.day)) {
      showLocked(
        `Türchen ${chapter.day} wartet noch.`,
        `Diese Nacht öffnet sich am ${formatDate(chapter.day)}. Bis dahin bleibt der Vorhang geschlossen.`,
        formatDate(chapter.day),
        locked,
        article
      );
      document.title = `Türchen ${chapter.day} — Winterhain`;
      addPreviewRibbon();
      applyPreviewLinks();
      return;
    }

    article.hidden = false;
    locked.hidden = true;
    document.title = `${chapter.title} — Winterhain`;
    const description = document.querySelector('meta[name="description"]');
    if (description) description.setAttribute("content", chapter.teaser);

    const dayLabel = document.querySelector("[data-chapter-day]");
    const title = document.querySelector("[data-chapter-title]");
    const teaser = document.querySelector("[data-chapter-teaser]");
    if (dayLabel) dayLabel.textContent = `Türchen ${chapter.day} · ${formatDate(chapter.day)}`;
    if (title) title.textContent = chapter.title;
    if (teaser) teaser.textContent = chapter.teaser;
    chapterMeta(chapter);
    chapterPeople(chapter);
    chapterPlace(chapter);

    const sparkNumber = document.querySelector("[data-spark-number]");
    const sparkName = document.querySelector("[data-spark-name]");
    if (sparkNumber) sparkNumber.textContent = String(chapter.day);
    if (sparkName) sparkName.textContent = chapter.spark;

    const text = document.querySelector("[data-chapter-text]");
    if (text) chapter.paragraphs.forEach((paragraph) => text.append(el("p", "", paragraph)));

    const pager = document.querySelector("[data-chapter-pager]");
    if (pager) {
      pager.append(
        pagerCard(byDay.get(chapter.day - 1), "prev", chapter.day > 1 && isUnlocked(chapter.day - 1)),
        pagerCard(byDay.get(chapter.day + 1), "next", chapter.day < 24 && isUnlocked(chapter.day + 1))
      );
    }

    markRead(chapter.day);
    addPreviewRibbon();
    applyPreviewLinks();
    initReadingProgress(article);
  }

  function showLocked(title, copy, date, locked, article) {
    article.hidden = true;
    locked.hidden = false;
    const titleNode = locked.querySelector("[data-locked-title]");
    const copyNode = locked.querySelector("[data-locked-copy]");
    const dateNode = locked.querySelector("[data-locked-date]");
    if (titleNode) titleNode.textContent = title;
    if (copyNode) copyNode.textContent = copy;
    if (dateNode) {
      dateNode.textContent = date || "Bald";
      dateNode.hidden = !date;
    }
  }

  function initReadingProgress(article) {
    const bar = document.querySelector("[data-progress-bar]");
    if (!bar) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const top = article.offsetTop;
      const height = Math.max(1, article.offsetHeight - window.innerHeight * 0.65);
      const value = Math.min(1, Math.max(0, (window.scrollY - top) / height));
      bar.style.width = `${(value * 100).toFixed(2)}%`;
    };
    const schedule = () => {
      if (!frame) frame = window.requestAnimationFrame(update);
    };
    update();
    window.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
  }

  initMenu();
  initHead();

  const page = document.body.dataset.page;
  if (page === "home") initHome();
  if (page === "chapter") renderChapterPage();
  if (page === "characters") renderCharactersPage();
})();

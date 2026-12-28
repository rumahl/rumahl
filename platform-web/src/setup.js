/* Progressive enhancement for first-run setup. Without JavaScript all wizard
   steps remain a single valid form that posts to /setup. */
(() => {
  document.documentElement.classList.add("setup-js");
  const texts = {
    de: {
      title: "rumahl OS einrichten",
      eyebrow: "Erste Einrichtung",
      splash: "rumahl OS wird vorbereitet …",
      step_of: "Schritt {current} von {total}",
      step1_title: "Sprache & Region",
      step1_intro: "Wähle Sprache, Land, Zeitzone und Tastaturlayout für dein Gerät.",
      language: "Sprache",
      language_de: "Deutsch",
      language_en: "English",
      language_de_hint: "Deutschland · Deutsch",
      language_en_hint: "International · English",
      country: "Land",
      timezone: "Zeitzone",
      keyboard: "Tastaturlayout",
      step2_title: "Konto & Gerät",
      step2_intro: "Lege dein Administratorkonto und den Namen des Geräts fest.",
      account_heading: "Administratorkonto",
      username: "Benutzername",
      display_name: "Anzeigename",
      hostname: "Gerätename",
      hostname_hint: "Name, unter dem das Gerät in deinem Netzwerk erscheint.",
      step3_title: "Sicherheit",
      step3_intro: "Wähle ein starkes Passwort und ein unabhängiges Wiederherstellungspasswort.",
      security_heading: "Passwort",
      password: "Passwort",
      password_repeat: "Passwort wiederholen",
      password_hint: "Mindestens 15 Zeichen.",
      recovery_heading: "Wiederherstellungspasswort",
      recovery_hint: "Mindestens 15 Zeichen. Du brauchst es nur, wenn rumahl OS nicht mehr startet.",
      recovery_repeat: "Wiederherstellungspasswort wiederholen",
      safety_heading: "Sicherheit",
      safety_text: "Das Administratorkonto und das Wiederherstellungspasswort bleiben getrennt.",
      step4_title: "Barrierefreiheit",
      step4_intro: "Passe Darstellung und Bewegung an deine Bedürfnisse an.",
      text_size: "Textgröße",
      text_size_standard: "100 % · Standard",
      text_size_large: "115 % · Größer",
      text_size_xlarge: "130 % · Sehr groß",
      strong_text: "Kräftigerer Begleittext",
      strong_text_hint: "Zeigt gedämpften Text in derselben Farbe wie den Haupttext.",
      strong_focus: "Deutlicherer Fokusrahmen",
      strong_focus_hint: "Hebt das aktive Bedienelement bei der Tastaturnavigation hervor.",
      underline_links: "Links unterstreichen",
      underline_links_hint: "Macht Links auch ohne Farbunterschied erkennbar.",
      reduce_motion: "Bewegung reduzieren",
      reduce_motion_hint: "Reduziert Übergänge und Animationen in der Oberfläche.",
      reduce_transparency: "Transparenz reduzieren",
      reduce_transparency_hint: "Verwendet deckende Flächen, damit der Hintergrund weniger durchscheint.",
      preview: "Vorschau",
      preview_sample: "Franz jagt im komplett verwahrlosten Taxi quer durch Bayern.",
      step5_title: "Übersicht",
      step5_intro: "Prüfe deine Angaben und schließe die Einrichtung ab.",
      review_note: "Deine Angaben werden vor dem Abschluss zusammengefasst.",
      review_language: "Sprache",
      review_country: "Land",
      review_timezone: "Zeitzone",
      review_keyboard: "Tastaturlayout",
      review_account: "Administratorkonto",
      review_device: "Gerätename",
      review_accessibility: "Barrierefreiheit",
      review_security: "Sicherheit",
      review_security_value: "Passwörter werden sicher verschlüsselt gespeichert.",
      review_enabled: "Aktiviert",
      review_disabled: "Aus",
      back: "Zurück",
      next: "Weiter",
      submit: "Gerät einrichten",
      busy: "Einrichtung läuft …",
      certificate: "Gerätezertifikat herunterladen",
    },
    en: {
      title: "Set up rumahl OS",
      eyebrow: "First-time setup",
      splash: "Preparing rumahl OS …",
      step_of: "Step {current} of {total}",
      step1_title: "Language & region",
      step1_intro: "Choose language, country, time zone and keyboard layout for your device.",
      language: "Language",
      language_de: "German",
      language_en: "English",
      language_de_hint: "Germany · German",
      language_en_hint: "International · English",
      country: "Country",
      timezone: "Time zone",
      keyboard: "Keyboard layout",
      step2_title: "Account & device",
      step2_intro: "Choose your administrator account and the device name.",
      account_heading: "Administrator account",
      username: "Username",
      display_name: "Display name",
      hostname: "Device name",
      hostname_hint: "The name this device uses on your network.",
      step3_title: "Security",
      step3_intro: "Choose a strong password and a separate recovery password.",
      security_heading: "Password",
      password: "Password",
      password_repeat: "Repeat password",
      password_hint: "At least 15 characters.",
      recovery_heading: "Recovery password",
      recovery_hint: "At least 15 characters. You only need it if rumahl OS cannot start.",
      recovery_repeat: "Repeat recovery password",
      safety_heading: "Safety",
      safety_text: "Your administrator account and recovery password stay separate.",
      step4_title: "Accessibility",
      step4_intro: "Adjust display and motion to your needs.",
      text_size: "Text size",
      text_size_standard: "100 % · Default",
      text_size_large: "115 % · Larger",
      text_size_xlarge: "130 % · Extra large",
      strong_text: "Stronger secondary text",
      strong_text_hint: "Give subdued text the same color as primary text.",
      strong_focus: "Stronger focus outline",
      strong_focus_hint: "Make the active control easier to spot when moving with the keyboard.",
      underline_links: "Underline links",
      underline_links_hint: "Mark links with an underline so they are recognizable without relying on color.",
      reduce_motion: "Reduce motion",
      reduce_motion_hint: "Limit transitions and animations throughout the shell.",
      reduce_transparency: "Reduce transparency",
      reduce_transparency_hint: "Use solid surfaces so the wallpaper shows through less.",
      preview: "Preview",
      preview_sample: "The quick brown fox jumps over the lazy dog.",
      step5_title: "Review",
      step5_intro: "Review your settings and finish setup.",
      review_note: "Your settings are summarized before finishing.",
      review_language: "Language",
      review_country: "Country",
      review_timezone: "Time zone",
      review_keyboard: "Keyboard layout",
      review_account: "Administrator account",
      review_device: "Device name",
      review_accessibility: "Accessibility",
      review_security: "Security",
      review_security_value: "Passwords are stored securely.",
      review_enabled: "Enabled",
      review_disabled: "Off",
      back: "Back",
      next: "Next",
      submit: "Set up device",
      busy: "Setting up …",
      certificate: "Download device certificate",
    },
  };
  const messages = {
    de: {
      "invalid-username": "Bitte gib einen gültigen Benutzernamen ein (Buchstaben, Zahlen, Punkte, Bindestriche, Unterstriche).",
      "invalid-display-name": "Bitte gib einen gültigen Anzeigenamen ein.",
      "invalid-hostname": "Bitte gib einen gültigen Gerätenamen ein (Buchstaben, Zahlen und Bindestriche).",
      "invalid-country": "Bitte wähle ein gültiges Land aus.",
      "invalid-timezone": "Bitte wähle eine gültige Zeitzone aus.",
      "invalid-keyboard": "Bitte wähle ein gültiges Tastaturlayout aus.",
      "invalid-accessibility": "Bitte prüfe die Barrierefreiheits-Einstellungen.",
      "password-too-short": "Das Passwort muss mindestens 15 Zeichen lang sein.",
      "password-too-long": "Das Passwort ist zu lang.",
      "password-invalid": "Dieses Passwort kann nicht verwendet werden. Bitte wähle ein anderes.",
      "password-blocked": "Dieses Passwort kann nicht verwendet werden. Bitte wähle ein anderes.",
      "password-mismatch": "Die beiden Passwörter stimmen nicht überein.",
      "recovery-password-too-short": "Das Wiederherstellungspasswort muss mindestens 15 Zeichen lang sein.",
      "recovery-password-invalid": "Dieses Wiederherstellungspasswort kann nicht verwendet werden. Bitte wähle ein anderes.",
      "recovery-password-mismatch": "Die beiden Wiederherstellungspasswörter stimmen nicht überein.",
      "already-completed": "Dieses Gerät wurde bereits eingerichtet.",
      "setup-running": "Einrichtung läuft …",
      "opening": "Anmeldung wird geöffnet …",
      "restart-timeout": "Der Neustart dauert länger als erwartet. Öffne die Anmeldung in Kürze erneut.",
      "manual-restart": "Der automatische Neustart konnte nicht ausgelöst werden.",
      "restart-waiting": "Neustart wird ausgelöst …",
      "restarting-device": "Gerät wird neu gestartet …",
      "restart-failed": "Der Neustart konnte nicht ausgelöst werden. Bitte versuche es erneut.",
      "unavailable": "Die Einrichtung ist derzeit nicht möglich. Bitte versuche es erneut.",
    },
    en: {
      "invalid-username": "Enter a valid username (letters, numbers, dots, hyphens and underscores).",
      "invalid-display-name": "Enter a valid display name.",
      "invalid-hostname": "Enter a valid device name (letters, numbers and hyphens).",
      "invalid-country": "Choose a valid country.",
      "invalid-timezone": "Choose a valid time zone.",
      "invalid-keyboard": "Choose a valid keyboard layout.",
      "invalid-accessibility": "Please check the accessibility settings.",
      "password-too-short": "The password must contain at least 15 characters.",
      "password-too-long": "The password is too long.",
      "password-invalid": "This password cannot be used. Please choose another one.",
      "password-blocked": "This password cannot be used. Please choose another one.",
      "password-mismatch": "The two passwords do not match.",
      "recovery-password-too-short": "The recovery password must contain at least 15 characters.",
      "recovery-password-invalid": "This recovery password cannot be used. Please choose another one.",
      "recovery-password-mismatch": "The two recovery passwords do not match.",
      "already-completed": "This device has already been set up.",
      "setup-running": "Setting up …",
      "opening": "Opening sign-in …",
      "restart-timeout": "The restart is taking longer than expected. Try opening sign-in again shortly.",
      "manual-restart": "The automatic restart could not be started.",
      "restart-waiting": "Starting the restart …",
      "restarting-device": "Restarting device …",
      "restart-failed": "The restart could not be started. Please try again.",
      "unavailable": "Setup is unavailable right now. Please try again.",
    },
  };

  let language = (document.documentElement.lang || "en").toLowerCase().startsWith("de") ? "de" : "en";
  const t = key => (texts[language] && texts[language][key]) || key;
  const message = code => (messages[language] && messages[language][code]) || messages[language].unavailable;
  const field = (form, name) => {
    const input = form.elements.namedItem(name);
    return input && typeof input.value === "string" ? input.value : "";
  };

  const windowEl = document.querySelector("[data-setup-window]");
  const splash = document.querySelector("[data-setup-splash]");
  const donePage = document.querySelector("[data-setup-done]");
  if (windowEl && !donePage) {
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ||
      document.documentElement.dataset.loginMotion === "reduced";
    let opened = false;
    const openWindow = () => {
      if (opened) return;
      opened = true;
      windowEl.classList.add("is-ready");
      windowEl.dataset.ready = "true";
    };
    if (reduce) openWindow();
    else {
      window.setTimeout(openWindow, 1350);
      splash?.addEventListener("click", openWindow);
      document.addEventListener("keydown", () => openWindow(), { once: true });
    }
  } else if (windowEl) {
    windowEl.classList.add("is-ready");
  }

  const localizeOptions = select => {
    if (!select) return;
    for (const option of select.options) {
      const de = option.dataset.de;
      const en = option.dataset.en;
      if (de || en) option.textContent = language === "de" ? (de || en) : (en || de);
    }
  };

  const setupForm = document.querySelector("[data-setup-form]");
  if (setupForm) {
    const steps = [...setupForm.querySelectorAll("[data-step]")];
    const total = steps.length;
    const stepLabel = setupForm.closest(".setup-window")?.querySelector("[data-setup-step-label]");
    const title = setupForm.closest(".setup-window")?.querySelector("[data-setup-title]");
    const intro = setupForm.closest(".setup-window")?.querySelector("[data-setup-intro]");
    const progress = setupForm.closest(".setup-window")?.querySelector("[data-setup-progress]");
    const status = setupForm.querySelector("[data-setup-status]");
    const back = setupForm.querySelector("[data-setup-back]");
    const next = setupForm.querySelector("[data-setup-next]");
    const submit = setupForm.querySelector("[data-setup-submit]");
    const localeInput = setupForm.querySelector("[data-setup-locale]");
    const countrySelect = setupForm.querySelector("[data-setup-country]");
    const timezoneSelect = setupForm.querySelector("[data-setup-timezone]");
    const keyboardSelect = setupForm.querySelector("[data-setup-keyboard]");
    const textScaleSelect = setupForm.querySelector("[data-setup-text-scale]");
    const accessibilityInputs = [...setupForm.querySelectorAll("[data-setup-a11y]")];
    const preview = setupForm.querySelector("[data-setup-preview]");
    const review = setupForm.querySelector("[data-setup-review]");
    const languageButtons = [...setupForm.querySelectorAll("[data-setup-language]")];
    let current = 0;
    let submitting = false;

    if (progress) {
      progress.replaceChildren();
      for (let index = 0; index < total; index += 1) {
        const dot = document.createElement("span");
        dot.className = "setup-progress-dot";
        progress.append(dot);
      }
    }

    const accessibilityValue = () => {
      const value = {};
      for (const input of accessibilityInputs) value[input.dataset.setupA11y] = input.checked;
      return value;
    };
    const scaleValue = () => Number(textScaleSelect?.value || 100);

    const applyAccessibilityPreview = () => {
      const value = accessibilityValue();
      const scale = scaleValue();
      if (preview) {
        preview.style.fontSize = `${scale / 100}rem`;
        preview.style.fontWeight = value.strongText ? "600" : "";
        preview.style.textDecoration = value.underlineLinks ? "underline" : "";
      }
      document.documentElement.classList.toggle("setup-strong-text", value.strongText);
      document.documentElement.classList.toggle("setup-underline-links", value.underlineLinks);
      document.documentElement.classList.toggle("setup-strong-focus", value.strongFocus);
      document.documentElement.classList.toggle("setup-reduce-motion", value.reduceMotion);
      document.documentElement.classList.toggle("setup-reduce-transparency", value.reduceTransparency);
    };

    const updateTranslations = () => {
      document.documentElement.lang = language;
      document.querySelectorAll("[data-i18n]").forEach(node => {
        const key = node.dataset.i18n;
        if (texts[language] && texts[language][key]) node.textContent = texts[language][key];
      });
      if (textScaleSelect) {
        const keys = { 100: "text_size_standard", 115: "text_size_large", 130: "text_size_xlarge" };
        for (const option of textScaleSelect.options) {
          const key = keys[option.value];
          if (key) option.textContent = t(key);
        }
      }
      for (const select of [countrySelect, keyboardSelect]) localizeOptions(select);
      for (const button of languageButtons) {
        button.setAttribute("aria-pressed", String(button.dataset.setupLanguage === localeInput.value));
      }
      if (steps[current]) {
        if (stepLabel) stepLabel.textContent = t("step_of").replace("{current}", String(current + 1)).replace("{total}", String(total));
        if (title) title.textContent = t(steps[current].dataset.titleKey || "title");
        if (intro) intro.textContent = t(steps[current].dataset.introKey || "");
      }
    };

    const fail = (code, focus) => {
      if (!status) return;
      status.textContent = message(code);
      status.setAttribute("role", "alert");
      if (focus && typeof focus.focus === "function") focus.focus();
    };
    const clearStatus = () => {
      if (!status) return;
      status.textContent = "";
      status.removeAttribute("role");
    };
    const validateStep = index => {
      if (index === 0) {
        if (!countrySelect?.value) { fail("invalid-country", countrySelect); return false; }
        if (!timezoneSelect?.value) { fail("invalid-timezone", timezoneSelect); return false; }
        if (!keyboardSelect?.value) { fail("invalid-keyboard", keyboardSelect); return false; }
      } else if (index === 1) {
        const usernameInput = setupForm.elements.namedItem("username");
        const displayInput = setupForm.elements.namedItem("displayName");
        const hostnameInput = setupForm.elements.namedItem("hostname");
        const username = field(setupForm, "username").trim().toLowerCase();
        const displayName = field(setupForm, "displayName").trim();
        const hostname = field(setupForm, "hostname").trim().toLowerCase();
        if (usernameInput) usernameInput.value = username;
        if (hostnameInput) hostnameInput.value = hostname;
        if (!/^[a-z0-9][a-z0-9._-]{0,31}$/.test(username)) { fail("invalid-username", usernameInput); return false; }
        if (!displayName || displayName.length > 128) { fail("invalid-display-name", displayInput); return false; }
        if (!/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(hostname)) { fail("invalid-hostname", hostnameInput); return false; }
      } else if (index === 2) {
        const passwordInput = setupForm.elements.namedItem("password");
        const confirmationInput = setupForm.elements.namedItem("passwordConfirmation");
        const recoveryInput = setupForm.elements.namedItem("recoveryPassword");
        const recoveryConfirmationInput = setupForm.elements.namedItem("recoveryPasswordConfirmation");
        const password = field(setupForm, "password");
        const confirmation = field(setupForm, "passwordConfirmation");
        const recovery = field(setupForm, "recoveryPassword");
        const recoveryConfirmation = field(setupForm, "recoveryPasswordConfirmation");
        if (Array.from(password).length < 15) { fail("password-too-short", passwordInput); return false; }
        if (password !== confirmation) { fail("password-mismatch", confirmationInput); return false; }
        const canonicalRecovery = Array.from(recovery).filter(character => character !== "-" && !/\s/.test(character)).join("").toUpperCase();
        if (Array.from(canonicalRecovery).length < 15) { fail("recovery-password-too-short", recoveryInput); return false; }
        if (recovery !== recoveryConfirmation) { fail("recovery-password-mismatch", recoveryConfirmationInput); return false; }
      } else if (index === 3) {
        if (![100, 115, 130].includes(scaleValue())) { fail("invalid-accessibility", textScaleSelect); return false; }
      }
      return true;
    };

    const renderReview = () => {
      if (!review) return;
      review.replaceChildren();
      const value = accessibilityValue();
      const a11y = [];
      if (scaleValue() !== 100) a11y.push(`${scaleValue()} %`);
      const labels = {
        strongText: "strong_text", strongFocus: "strong_focus",
        underlineLinks: "underline_links", reduceMotion: "reduce_motion",
        reduceTransparency: "reduce_transparency",
      };
      for (const [key, labelKey] of Object.entries(labels)) if (value[key]) a11y.push(t(labelKey));
      const selectedLanguage = localeInput.value.startsWith("de") ? t("language_de") : t("language_en");
      const countryOption = countrySelect?.selectedOptions?.[0];
      const keyboardOption = keyboardSelect?.selectedOptions?.[0];
      const rows = [
        ["review_language", selectedLanguage],
        ["review_country", countryOption ? countryOption.textContent : (countrySelect?.value || "—")],
        ["review_timezone", timezoneSelect?.value || "—"],
        ["review_keyboard", keyboardOption ? keyboardOption.textContent : (keyboardSelect?.value || "—")],
        ["review_account", `${field(setupForm, "username").trim().toLowerCase()} · ${field(setupForm, "displayName").trim()}`],
        ["review_device", field(setupForm, "hostname").trim().toLowerCase()],
        ["review_accessibility", a11y.length ? a11y.join(", ") : t("review_disabled")],
        ["review_security", t("review_security_value")],
      ];
      for (const [labelKey, summary] of rows) {
        const row = document.createElement("div");
        row.className = "setup-review-row";
        const dt = document.createElement("dt");
        dt.textContent = t(labelKey);
        const dd = document.createElement("dd");
        dd.textContent = summary;
        row.append(dt, dd);
        review.append(row);
      }
    };

    const showStep = (index, moveFocus = true) => {
      current = Math.max(0, Math.min(total - 1, index));
      clearStatus();
      steps.forEach((step, stepIndex) => { step.hidden = stepIndex !== current; });
      for (const button of languageButtons) button.setAttribute("aria-pressed", String(button.dataset.setupLanguage === localeInput.value));
      if (back) back.disabled = current === 0;
      if (next) next.hidden = current === total - 1;
      if (submit) submit.hidden = current !== total - 1;
      if (stepLabel) stepLabel.textContent = t("step_of").replace("{current}", String(current + 1)).replace("{total}", String(total));
      if (title) title.textContent = t(steps[current].dataset.titleKey || "title");
      if (intro) intro.textContent = t(steps[current].dataset.introKey || "");
      if (progress) {
        progress.setAttribute("aria-valuenow", String(current + 1));
        progress.setAttribute("aria-valuemax", String(total));
        [...progress.children].forEach((dot, dotIndex) => {
          dot.classList.toggle("is-active", dotIndex === current);
          dot.classList.toggle("is-complete", dotIndex < current);
        });
      }
      if (current === total - 1) renderReview();
      if (moveFocus) {
        const focusTarget = steps[current].querySelector("input:not([type=hidden]), select, textarea") || steps[current];
        if (focusTarget && typeof focusTarget.focus === "function") {
          try { focusTarget.focus({ preventScroll: true }); } catch { focusTarget.focus(); }
        }
      }
    };

    const applyLanguage = (localeValue, changeKeyboard = false) => {
      const previous = language;
      language = String(localeValue || "").startsWith("de") ? "de" : "en";
      if (localeInput) localeInput.value = language === "de" ? "de-DE" : "en-US";
      if (changeKeyboard && keyboardSelect) {
        const previousDefault = previous === "de" ? "de" : "us";
        if (keyboardSelect.value === previousDefault) keyboardSelect.value = language === "de" ? "de" : "us";
      }
      updateTranslations();
      showStep(current, false);
      renderReview();
    };

    for (const button of languageButtons) {
      button.addEventListener("click", () => applyLanguage(button.dataset.setupLanguage, true));
    }
    countrySelect?.addEventListener("change", () => {
      const option = countrySelect.selectedOptions?.[0];
      if (timezoneSelect && option?.dataset.timezone) timezoneSelect.value = option.dataset.timezone;
    });
    textScaleSelect?.addEventListener("change", () => {
      applyAccessibilityPreview();
    });
    for (const input of accessibilityInputs) {
      input.addEventListener("change", () => {
        applyAccessibilityPreview();
      });
    }
    back?.addEventListener("click", () => showStep(current - 1));
    next?.addEventListener("click", () => { if (validateStep(current)) showStep(current + 1); });
    setupForm.addEventListener("keydown", event => {
      if (event.key !== "Enter" || event.target.tagName === "TEXTAREA" || event.target.tagName === "BUTTON") return;
      if (current < total - 1) {
        event.preventDefault();
        if (validateStep(current)) showStep(current + 1);
      }
    });

    const clearPasswords = () => {
      setupForm.querySelectorAll('input[type="password"]').forEach(input => { input.value = ""; });
    };
    const rememberSetupPreferences = a11y => {
      try {
        localStorage.setItem("rumahl.locale", language);
        localStorage.setItem("rumahl.accessibility", JSON.stringify({
          strongText: a11y.strongText,
          strongFocus: a11y.strongFocus,
          underlineLinks: a11y.underlineLinks,
        }));
        const preferences = {
          language,
          locale: localeInput.value,
          country: countrySelect?.value || "",
          timezone: timezoneSelect?.value || "",
          keyboard: keyboardSelect?.value || "",
          accessibility: a11y,
        };
        localStorage.setItem("rumahl.setup.preferences", JSON.stringify(preferences));
        let appearance = { version: 1, tokens: {} };
        try {
          const existing = JSON.parse(localStorage.getItem("rumahl.login.appearance.v1") || "null");
          if (existing && existing.version === 1 && existing.tokens && typeof existing.tokens === "object") appearance = existing;
        } catch { /* keep fresh appearance */ }
        if (a11y.reduceMotion) appearance.motion = "reduced";
        if (a11y.reduceTransparency) appearance.material = "solid";
        localStorage.setItem("rumahl.login.appearance.v1", JSON.stringify(appearance));
      } catch { /* storage can be disabled */ }
    };

    setupForm.addEventListener("submit", event => {
      event.preventDefault();
      if (submitting) return;
      if (current < total - 1) {
        if (validateStep(current)) showStep(current + 1);
        return;
      }
      for (let index = 0; index < total; index += 1) {
        if (!validateStep(index)) { showStep(index); return; }
      }
      const a11y = {
        textScale: scaleValue(),
        ...accessibilityValue(),
      };
      const payload = {
        username: field(setupForm, "username").trim().toLowerCase(),
        displayName: field(setupForm, "displayName").trim(),
        hostname: field(setupForm, "hostname").trim().toLowerCase(),
        password: field(setupForm, "password"),
        passwordConfirmation: field(setupForm, "passwordConfirmation"),
        recoveryPassword: field(setupForm, "recoveryPassword"),
        recoveryPasswordConfirmation: field(setupForm, "recoveryPasswordConfirmation"),
        locale: language === "de" ? "de-DE" : "en-US",
        country: countrySelect?.value || undefined,
        timezone: timezoneSelect?.value || undefined,
        keyboard: keyboardSelect?.value || undefined,
        accessibility: a11y,
      };
      submitting = true;
      if (submit) submit.disabled = true;
      if (back) back.disabled = true;
      if (next) next.disabled = true;
      if (status) {
        status.textContent = message("setup-running");
        status.removeAttribute("role");
      }
      setupForm.setAttribute("aria-busy", "true");
      void (async () => {
        try {
          const response = await fetch("/api/v1/setup/complete", {
            method: "POST",
            credentials: "same-origin",
            cache: "no-store",
            redirect: "error",
            headers: { "Content-Type": "application/json", Accept: "application/json" },
            body: JSON.stringify(payload),
          });
          let result = {};
          try { result = await response.json(); } catch { /* ignore */ }
          if (response.ok && result.ok) {
            clearPasswords();
            rememberSetupPreferences(a11y);
            if (status) status.textContent = message("opening");
            window.location.replace("/setup/done");
            return;
          }
          if (response.status === 409) {
            clearPasswords();
            window.location.replace("/login");
            return;
          }
          const code = typeof result.error === "string" ? result.error : "unavailable";
          const serverField = typeof result.field === "string" ? result.field : "";
          const fieldSteps = {
            country: 0, timezone: 0, keyboard: 0, locale: 0,
            username: 1, displayName: 1, hostname: 1,
            password: 2, passwordConfirmation: 2,
            recoveryPassword: 2, recoveryPasswordConfirmation: 2,
            accessibility: 3,
          };
          if (serverField in fieldSteps) showStep(fieldSteps[serverField], false);
          if (serverField === "country") countrySelect?.focus();
          else if (serverField === "timezone") timezoneSelect?.focus();
          else if (serverField === "keyboard") keyboardSelect?.focus();
          else if (serverField === "accessibility") textScaleSelect?.focus();
          fail(code);
        } catch {
          fail("unavailable");
        } finally {
          submitting = false;
          if (submit) {
            submit.disabled = false;
            submit.textContent = t("submit");
          }
          if (back) back.disabled = current === 0;
          if (next) next.disabled = false;
          setupForm.removeAttribute("aria-busy");
        }
      })();
    });

    const initialLocale = localeInput?.value || (language === "de" ? "de-DE" : "en-US");
    language = String(initialLocale).startsWith("de") ? "de" : "en";
    if (localeInput) localeInput.value = language === "de" ? "de-DE" : "en-US";
    updateTranslations();
    for (const select of [countrySelect, timezoneSelect, keyboardSelect, textScaleSelect]) localizeOptions(select);
    applyAccessibilityPreview();
    showStep(0, false);
  }

  const done = document.querySelector("[data-setup-done]");
  if (done) {
    const status = done.querySelector("[data-setup-status]");
    const spinner = done.querySelector("[data-setup-spinner]");
    const restartButton = done.querySelector("[data-setup-restart]");
    const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
    const setStatus = (text, alert = false, busy = false) => {
      if (status) status.textContent = text;
      if (spinner) spinner.hidden = !busy;
      done.toggleAttribute("aria-busy", busy);
      const line = status ? status.parentElement : null;
      if (line) {
        if (alert) line.setAttribute("role", "alert");
        else line.setAttribute("role", "status");
      }
    };
    const enableRestart = () => {
      if (!restartButton) return;
      restartButton.hidden = false;
      if (restartButton.dataset.bound === "true") return;
      restartButton.dataset.bound = "true";
      restartButton.addEventListener("click", () => void triggerRestart());
    };
    const waitForLogin = async initialDelay => {
      const startedAt = Date.now();
      let sawDown = false;
      await wait(initialDelay);
      for (let attempt = 0; attempt < 180; attempt += 1) {
        try {
          // The public readiness probe is lightweight and is not an
          // authentication route. Only open the sign-in page once the
          // platform is actually back.
          const response = await fetch("/api/v1/ready", {
            method: "GET",
            credentials: "same-origin",
            cache: "no-store",
            redirect: "manual",
          });
          let ready = false;
          if (response.ok) {
            try { ready = (await response.json()).ready === true; } catch { /* ignore */ }
          }
          if (ready) {
            const elapsed = Date.now() - startedAt;
            if (sawDown || elapsed >= 15000) {
              setStatus(message("opening"), false, false);
              window.location.replace("/login");
              return;
            }
          }
        } catch {
          if (!sawDown) {
            sawDown = true;
            setStatus(message("restarting-device"), false, true);
          }
        }
        await wait(1000);
      }
      setStatus(message("restart-timeout"), true, false);
      enableRestart();
    };
    const triggerRestart = async () => {
      if (!restartButton) return;
      if (restartButton.dataset.running === "true") return;
      restartButton.dataset.running = "true";
      restartButton.disabled = true;
      setStatus(message("restart-waiting"), false, true);
      let ok = false;
      try {
        const response = await fetch("/api/v1/setup/restart", {
          method: "POST",
          credentials: "same-origin",
          cache: "no-store",
          redirect: "error",
          headers: { "Content-Type": "application/json", Accept: "application/json" },
          body: "{}",
        });
        ok = response.ok;
      } catch {
        ok = false;
      }
      if (ok) {
        await waitForLogin(2200);
        return;
      }
      delete restartButton.dataset.running;
      restartButton.disabled = false;
      setStatus(message("restart-failed"), true, false);
    };
    enableRestart();
  }
})();

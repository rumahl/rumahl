/* First-device setup wizard: progressive enhancement only. Without JavaScript
   the form still posts every field and the server validates everything. */
(() => {
  const form = document.querySelector("[data-setup-form]");
  const body = form && form.closest("[data-setup-step]");
  if (!form || !body) return;

  const data = form.dataset;
  const panels = Array.from(form.querySelectorAll("[data-step-panel]"));
  const steps = Array.from(document.querySelectorAll(".setup-progress li"));
  const back = form.querySelector("[data-setup-back]");
  const next = form.querySelector("[data-setup-next]");
  const create = form.querySelector("[data-setup-create]");
  const LAST_STEP = 4;
  let step = Math.min(LAST_STEP, Math.max(1, Number(data.step || "1") || 1));

  const syncSummary = () => {
    if (summaryUsername) summaryUsername.textContent = username ? username.value.trim() : "";
    if (summaryDisplay) summaryDisplay.textContent = display ? display.value.trim() : "";
  };

  const show = (value) => {
    syncSummary();
    step = Math.min(LAST_STEP, Math.max(1, value));
    body.dataset.enhanced = "true";
    // Native validation cannot focus a field on a hidden step, so the wizard
    // validates the current step itself. Without JavaScript the form keeps
    // its native `required` checks.
    form.noValidate = true;
    body.dataset.setupStep = String(step);
    panels.forEach((panel) => {
      panel.classList.toggle("is-current", Number(panel.dataset.stepPanel) === step);
    });
    steps.forEach((item, index) => {
      item.dataset.state = index + 1 < step ? "done" : index + 1 === step ? "current" : "todo";
    });
    if (back) back.hidden = step === 1;
    if (next) next.hidden = step >= LAST_STEP;
    if (create) create.hidden = step < LAST_STEP;
    const current = panels.find((panel) => Number(panel.dataset.stepPanel) === step);
    // Inputs inside a collapsed sub-panel (Wi-Fi password) cannot take focus.
    const field = current && Array.from(current.querySelectorAll("input:not([type=hidden])"))
      .find((input) => !input.closest("[hidden]"));
    const target = field || (step < LAST_STEP ? next : create);
    if (target) target.focus({ preventScroll: true });
    if (step === 3) wifi.ready();
  };

  const errorFor = (input) => {
    const field = input.closest(".setup-field");
    if (!field) return null;
    let element = field.querySelector(".setup-field-error");
    if (!element) {
      element = document.createElement("p");
      element.className = "setup-field-error";
      element.id = `${input.id || input.name}-error`;
      field.appendChild(element);
    }
    return element;
  };

  const mark = (input, message) => {
    const element = errorFor(input);
    if (!element) return;
    if (message) {
      element.textContent = message;
      input.setAttribute("aria-invalid", "true");
    } else {
      element.remove();
      input.removeAttribute("aria-invalid");
    }
  };

  const username = form.querySelector("#setup-username");
  const password = form.querySelector("#setup-password");
  const confirm = form.querySelector("#setup-confirm");
  const hostname = form.querySelector("#setup-hostname");
  const display = form.querySelector("#setup-display");
  const summaryUsername = form.querySelector("[data-summary-username]");
  const summaryDisplay = form.querySelector("[data-summary-display]");
  const usernamePattern = /^[a-z0-9](?:[a-z0-9._-]{0,62}[a-z0-9])?$/i;

  const validateAccount = () => {
    let first = null;
    if (username) {
      const value = username.value.trim();
      const valid = usernamePattern.test(value);
      mark(username, valid ? "" : data.msgUsername);
      if (!valid && !first) first = username;
    }
    if (password) {
      const valid = password.value.length >= 6 && password.value.length <= 1024;
      mark(password, valid ? "" : data.msgPassword);
      if (!valid && !first) first = password;
    }
    if (confirm) {
      const valid = password ? password.value === confirm.value : false;
      mark(confirm, valid ? "" : data.msgConfirm);
      if (!valid && !first) first = confirm;
    }
    if (first) first.focus();
    return !first;
  };

  const validateHostname = () => {
    if (!hostname) return true;
    const value = hostname.value.trim();
    const valid = !value || /^[a-z0-9][a-z0-9.-]{0,61}[a-z0-9]$/i.test(value);
    mark(hostname, valid ? "" : data.msgHostname);
    if (!valid) hostname.focus();
    return valid;
  };

  if (back) back.addEventListener("click", () => show(step - 1));
  if (next) next.addEventListener("click", () => {
    const valid = step <= 1 || step === 3 ? true : step === 2 ? validateAccount() : validateHostname();
    if (valid) show(step + 1);
  });
  form.addEventListener("submit", (event) => {
    const account = validateAccount();
    const device = validateHostname();
    if (!account || !device) {
      event.preventDefault();
      show(account ? LAST_STEP : 2);
    }
  });

  document.querySelectorAll("[data-reveal]").forEach((button) => {
    button.addEventListener("click", () => {
      const input = document.getElementById(button.dataset.reveal);
      if (!input) return;
      const shown = input.type === "text";
      input.type = shown ? "password" : "text";
      button.setAttribute("aria-label", shown ? data.msgShow : data.msgHide);
      button.title = shown ? data.msgShow : data.msgHide;
    });
  });

  if (password) {
    const meter = form.querySelector("[data-strength]");
    if (meter) {
      const fill = meter.querySelector("i");
      const label = meter.querySelector("small");
      password.addEventListener("input", () => {
        const value = password.value;
        meter.hidden = value.length === 0;
        let score = 0;
        if (value.length >= 6) score += 1;
        if (value.length >= 10) score += 1;
        if (/[0-9]/.test(value) && /[a-z]/i.test(value)) score += 1;
        if (/[^a-z0-9]/i.test(value)) score += 1;
        meter.dataset.level = score <= 1 ? "weak" : score === 2 ? "okay" : "strong";
        if (fill) fill.style.width = `${Math.min(100, 18 + score * 22)}%`;
        if (label) label.textContent = score <= 1 ? data.msgWeak : score === 2 ? data.msgOkay : data.msgStrong;
      });
    }
  }

  /* Wi-Fi in the network step. The list and the passphrase never reach the
     server-rendered form; they are a separate same-origin JSON request that is
     only accepted while the device has no account. */
  const wifi = (() => {
    const root = form.querySelector("[data-setup-wifi]");
    if (!root) return { ready() {} };
    const list = root.querySelector("[data-wifi-list]");
    const status = root.querySelector("[data-wifi-status]");
    const box = root.querySelector("[data-wifi-connect]");
    const passphrase = root.querySelector("[data-wifi-passphrase]");
    const passLabel = root.querySelector("[data-wifi-pass-label]");
    const submit = root.querySelector("[data-wifi-submit]");
    const scan = root.querySelector("[data-wifi-scan]");
    const error = root.querySelector("[data-wifi-error]");
    const labels = root.dataset;
    let state = null;
    let selected = null;
    let busy = false;
    let started = false;

    const showError = (message) => {
      if (!error) return;
      error.textContent = message || "";
      error.hidden = !message;
    };

    const setBusy = (value) => {
      busy = value;
      if (scan) scan.disabled = value;
      if (submit) submit.disabled = value;
      root.dataset.busy = value ? "true" : "false";
    };

    const request = async (body) => {
      const response = await fetch("/setup/wifi", {
        method: "POST",
        credentials: "same-origin",
        headers: { Accept: "application/json", "Content-Type": "application/json" },
        body: JSON.stringify(body)
      });
      const value = await response.json().catch(() => null);
      if (!response.ok || !value || value.ok !== true) {
        const code = value && value.error ? value.error : "unavailable";
        throw new Error(code);
      }
      return value;
    };

    const signalText = (signal) => {
      if (typeof signal !== "number") return "";
      return signal >= 75 ? "▂▄▆█" : signal >= 50 ? "▂▄▆" : signal >= 25 ? "▂▄" : "▂";
    };

    const render = (next) => {
      state = next;
      if (!list) return;
      list.textContent = "";
      const networks = Array.isArray(next.networks) ? next.networks : [];
      if (!next.available) {
        status.textContent = labels.msgUnavailable || labels.msgEmpty || "";
        list.hidden = true;
        box.hidden = true;
        return;
      }
      if (!networks.length) {
        list.hidden = true;
        status.textContent = labels.msgEmpty || "";
        return;
      }
      list.hidden = false;
      networks.forEach((network) => {
        const item = document.createElement("li");
        const button = document.createElement("button");
        button.type = "button";
        button.className = "setup-wifi-network";
        button.dataset.ssid = network.ssid;
        if (network.connected) button.dataset.connected = "true";
        const name = document.createElement("span");
        name.textContent = network.ssid;
        const meta = document.createElement("small");
        const security = network.security === "open" ? labels.msgOpen : network.security;
        meta.textContent = `${security}${network.connected ? " · ✓" : ""}`;
        const bars = document.createElement("em");
        bars.setAttribute("aria-hidden", "true");
        bars.textContent = signalText(network.signal);
        button.append(name, meta, bars);
        button.addEventListener("click", () => choose(network));
        item.appendChild(button);
        list.appendChild(item);
      });
      const connected = networks.find((network) => network.connected);
      status.textContent = connected
        ? `${connected.ssid} · ${labels.msgConnected || ""}`
        : labels.msgHint || status.textContent;
      setBusy(busy);
    };

    const choose = (network) => {
      if (busy) return;
      selected = network;
      showError("");
      if (network.security === "open") {
        void connect("");
        return;
      }
      if (box) {
        box.hidden = false;
        if (passLabel) passLabel.textContent = `${labels.msgPassword || ""} · ${network.ssid}`;
        if (passphrase) { passphrase.value = ""; passphrase.focus(); }
      }
      if (status) status.textContent = network.ssid;
    };

    const connect = async (secret) => {
      if (!selected || !state || busy) return;
      setBusy(true);
      showError("");
      if (status) status.textContent = `${labels.msgConnecting || ""} ${selected.ssid}`;
      try {
        const next = await request({
          action: "connect",
          interface: state.interface,
          ssid: selected.ssid,
          passphrase: secret
        });
        render(next);
        if (next.connected) {
          if (status) status.textContent = `${next.connected} · ${labels.msgConnected || ""}`;
        }
        if (box) box.hidden = true;
      } catch (failure) {
        const code = failure instanceof Error ? failure.message : "";
        showError(code === "wifi-timeout" ? labels.msgTimeout : labels.msgFailed);
        if (status) status.textContent = labels.msgHint || "";
      } finally {
        setBusy(false);
      }
    };

    const scanNow = async () => {
      if (busy) return;
      setBusy(true);
      showError("");
      if (status) status.textContent = labels.msgScanning || labels.msgHint || "";
      try {
        render(await request({ action: "scan" }));
      } catch {
        showError(labels.msgFailed);
      } finally {
        setBusy(false);
      }
    };

    if (scan) scan.addEventListener("click", () => void scanNow());
    if (submit) submit.addEventListener("click", () => {
      if (passphrase && passphrase.value.length > 0 && passphrase.value.length < 8) {
        showError(labels.msgFailed);
        return;
      }
      void connect(passphrase ? passphrase.value : "");
    });
    if (passphrase) passphrase.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        if (submit) submit.click();
      }
    });
    const cancel = root.querySelector("[data-wifi-cancel]");
    if (cancel) cancel.addEventListener("click", () => {
      if (box) box.hidden = true;
      showError("");
      selected = null;
    });

    const load = async () => {
      try {
        const response = await fetch("/setup/wifi", {
          credentials: "same-origin",
          headers: { Accept: "application/json" },
          cache: "no-store"
        });
        if (!response.ok) return;
        const value = await response.json();
        if (value && value.ok === true) render(value);
      } catch { /* the cable setup keeps working */ }
    };

    return {
      ready() {
        if (started) return;
        started = true;
        void load();
        // A scan takes several seconds; refresh once after the page settles so
        // the list is current without blocking the wizard.
        setTimeout(() => void scanNow(), 1200);
      }
    };
  })();


  /* Installing the running image onto a disk. The job runs outside this page
     (a transient systemd unit); the wizard polls its status file. */
  const installer = (() => {
    const root = form.querySelector("[data-setup-install]");
    if (!root) return { ready() {} };
    const labels = root.dataset;
    const list = root.querySelector("[data-install-disks]");
    const status = root.querySelector("[data-install-status]");
    const confirm = root.querySelector("[data-install-confirm]");
    const accept = root.querySelector("[data-install-accept]");
    const actions = root.querySelector("[data-install-actions]");
    const start = root.querySelector("[data-install-start]");
    const scan = root.querySelector("[data-install-scan]");
    const error = root.querySelector("[data-install-error]");
    const hint = status ? status.textContent : "";
    let selected = null;
    let timer = null;
    let installing = false;

    const showError = (message) => {
      if (!error) return;
      error.textContent = message || "";
      error.hidden = !message;
    };

    const request = async (method) => {
      const response = await fetch("/setup/installer", {
        method,
        credentials: "same-origin",
        headers: { Accept: "application/json", ...(method === "POST" ? { "Content-Type": "application/json" } : {}) },
        cache: "no-store",
        ...(method === "POST" ? { body: JSON.stringify({ action: "start", disk: selected }) } : {})
      });
      const value = await response.json().catch(() => null);
      if (!response.ok || !value) throw new Error("unavailable");
      return value;
    };

    const gigabytes = (bytes) => `${Math.round((Number(bytes) || 0) / 1e9)} GB`;

    const setInstalling = (value) => {
      installing = value;
      root.dataset.installing = value ? "true" : "false";
      if (next) next.disabled = value;
      if (create) create.disabled = value;
      if (scan) scan.disabled = value;
      if (back) back.disabled = value;
      if (value) {
        if (list) list.hidden = true;
        if (confirm) confirm.hidden = true;
        if (actions) actions.hidden = true;
      }
    };

    const schedule = () => {
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => void poll(), 1500);
    };

    const renderJob = (job) => {
      if (!job) return;
      if (job.done && !job.error) {
        setInstalling(false);
        if (status) status.textContent = labels.msgDone;
        return;
      }
      if (job.error) {
        setInstalling(false);
        if (status) status.textContent = labels.msgFailed;
        showError(`${labels.msgFailed} (${job.error})`);
        return;
      }
      setInstalling(true);
      if (status) status.textContent = `${labels.msgInstalling} ${job.phase || ""} ${job.progress || 0}%`;
      schedule();
    };

    const poll = async () => {
      try {
        const value = await request("GET");
        if (value && value.job) renderJob(value.job);
        else if (installing) schedule();
      } catch {
        if (installing) schedule();
      }
    };

    const choose = (disk) => {
      if (installing) return;
      selected = disk.name;
      Array.from(list.querySelectorAll("button")).forEach((button) => {
        if (button.dataset.disk === selected) button.dataset.selected = "true";
        else delete button.dataset.selected;
      });
      if (confirm) confirm.hidden = false;
      if (actions) actions.hidden = false;
      if (accept) accept.checked = false;
      if (start) start.disabled = true;
      showError("");
    };

    const render = (value) => {
      if (!value || value.available !== true) {
        root.hidden = true;
        return;
      }
      root.hidden = false;
      const disks = Array.isArray(value.disks) ? value.disks : [];
      if (!disks.length) {
        if (status) status.textContent = labels.msgEmpty;
        if (list) list.hidden = true;
        if (confirm) confirm.hidden = true;
        if (actions) actions.hidden = true;
        return;
      }
      if (status) status.textContent = hint;
      if (!list) return;
      list.textContent = "";
      disks.forEach((disk) => {
        const item = document.createElement("li");
        const button = document.createElement("button");
        button.type = "button";
        button.className = "setup-install-disk";
        button.dataset.disk = disk.name;
        const name = document.createElement("span");
        name.textContent = disk.path || disk.name;
        const meta = document.createElement("small");
        meta.textContent = [disk.model, gigabytes(disk.bytes), disk.removable ? "USB" : ""].filter(Boolean).join(" · ");
        button.append(name, meta);
        button.addEventListener("click", () => choose(disk));
        item.appendChild(button);
        list.appendChild(item);
      });
      list.hidden = false;
    };

    const load = async () => {
      try {
        const value = await request("GET");
        render(value);
        if (value && value.job) renderJob(value.job);
      } catch {
        root.hidden = true;
      }
    };

    if (scan) scan.addEventListener("click", () => { showError(""); void load(); });
    if (accept) accept.addEventListener("change", () => {
      if (start) start.disabled = !accept.checked || !selected;
    });
    if (start) start.addEventListener("click", async () => {
      if (!selected || (accept && !accept.checked)) return;
      showError("");
      try {
        const value = await request("POST");
        if (!value || value.ok !== true) throw new Error(value && value.error ? value.error : "failed");
        setInstalling(true);
        if (status) status.textContent = labels.msgInstalling;
        schedule();
      } catch (failure) {
        const code = failure instanceof Error ? failure.message : "";
        showError(`${labels.msgFailed} (${code})`);
      }
    });

    return {
      ready() {
        void load();
      }
    };
  })();

  installer.ready();
  show(step);
})();

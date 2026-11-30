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
    const field = current && current.querySelector("input:not([type=hidden])");
    const target = field || (step < LAST_STEP ? next : create);
    if (target) target.focus({ preventScroll: true });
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

  show(step);
})();

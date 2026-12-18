/* Standalone recovery: deliberately independent of the shell and its bundles. */
(function () {
  'use strict';
  // Install the offline kit so later failures can distinguish "this device is
  // offline" from "rumahl OS is unreachable" via the worker's network probe.
  if ('serviceWorker' in navigator && (location.protocol === 'https:' || location.hostname === 'localhost' || location.hostname === '127.0.0.1')) {
    navigator.serviceWorker.register('/service-worker.js', { scope: '/', updateViaCache: 'none' }).catch(() => { /* optional */ });
  }
  // Extensible recovery locales. English is the source language (the lookup
  // key); other languages are added per key in `rre-i18n.json`. Add a language
  // by adding one entry — no code change required.
  const I18N = (window.RRE_I18N && window.RRE_I18N.locales) || {};
  const LANGUAGE = ((document.documentElement.lang || navigator.language || 'en').slice(0, 2)).toLowerCase();
  const t = key => (I18N[LANGUAGE] && I18N[LANGUAGE][key]) || key;
  const el = (tag, text, parent) => {
    const node = document.createElement(tag);
    if (text != null) node.textContent = text;
    if (parent) parent.append(node);
    return node;
  };
  document.querySelectorAll('[data-i18n]').forEach(node => { node.textContent = t(node.dataset.i18n); });

  const ICONS = {
    overview: 'M4 4h7v7H4z M13 4h7v4h-7z M13 10h7v10h-7z M4 13h7v7H4z',
    apps: 'M4 5h16v5H4z M4 14h16v5H4z M7 7.5h.01 M7 16.5h.01',
    storage: 'M5 4h14l2 12v4H3v-4z M3 16h18 M16 18h2',
    network: 'M5 12.5a10 10 0 0114 0 M8.5 16a5 5 0 017 0 M12 19.5h.01',
    logs: 'M6 3h9l4 4v14H6z M14 3v5h5 M9 12h6 M9 16h6',
    boot: 'M12 3v8 M7.5 6.8a7 7 0 109 0',
    activity: 'M5 3h14v18H5z M8 8h8 M8 12h8 M8 16h5',
    backups: 'M3 7h18v13H3z M3 7l2-4h14l2 4 M10 12h4',
    system: 'M8 8h8v8H8z M4 9h2 M4 13h2 M18 9h2 M18 13h2 M9 4v2 M13 4v2 M9 18v2 M13 18v2',
    exit: 'M14 4h5v16h-5 M11 8l-4 4 4 4 M7 12h9',
    refresh: 'M20 11a8 8 0 10-2.3 6.3 M20 4v7h-7',
    download: 'M12 4v11 M8 11l4 4 4-4 M5 20h14',
    check: 'M12 21a9 9 0 100-18 9 9 0 000 18z M8 12l2.6 2.6L16 9',
    alert: 'M12 4l9 16H3z M12 10v4 M12 17h.01',
    error: 'M12 21a9 9 0 100-18 9 9 0 000 18z M9 9l6 6 M15 9l-6 6',
    info: 'M12 21a9 9 0 100-18 9 9 0 000 18z M12 11v5 M12 8h.01',
    spinner: 'M20 12a8 8 0 11-2.3-5.6',
    clock: 'M12 21a9 9 0 100-18 9 9 0 000 18z M12 7v5l3 2',
    search: 'M11 18a7 7 0 100-14 7 7 0 000 14z M16 16l5 5',
    play: 'M8 5l11 7-11 7z',
    stop: 'M6 6h12v12H6z',
    restart: 'M4 4v6h6 M4.5 15a8 8 0 101.7-8.5L4 10',
    wrench: 'M14.7 6.3a4 4 0 00-5.4 5.4L4 17l3 3 5.3-5.3a4 4 0 005.4-5.4l-2.3 2.3-2-2 2.3-2.3z',
    shield: 'M12 3l7 3v6c0 4.5-3 7.3-7 9-4-1.7-7-4.5-7-9V6z M9 12l2 2 4-4',
    lock: 'M7 11h10v9H7z M9 11V8a3 3 0 016 0v3',
    power: 'M12 3v8 M7.5 6.8a7 7 0 109 0',
    minimize: 'M6 12h12',
    maximize: 'M9 6h6a3 3 0 013 3v6a3 3 0 01-3 3H9a3 3 0 01-3-3V9a3 3 0 013-3z',
    restore: 'M9 9h5a3 3 0 013 3v5a3 3 0 01-3 3h-5a3 3 0 01-3-3v-5a3 3 0 013-3z M6 15V7a2 2 0 012-2h7',
    close: 'M7 7l10 10 M17 7L7 17',
    chevronLeft: 'M14 6l-6 6 6 6',
    chevronRight: 'M10 6l6 6-6 6',
    terminal: 'M4 5h16v14H4z M8 9l3 3-3 3 M13 15h4'
  };
  function svgIcon(name, className) {
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    svg.setAttribute('focusable', 'false');
    if (className) svg.setAttribute('class', className);
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', ICONS[name] || ICONS.info);
    svg.append(path);
    return svg;
  }

  const main = document.getElementById('rre-desktop');
  const notice = document.getElementById('operation-status');
  const healthChip = document.getElementById('health-chip');
  const healthChipLabel = document.getElementById('health-chip-label');
  const headerClock = document.getElementById('header-clock');
  const authGate = document.getElementById('auth-gate');
  const authForm = document.getElementById('auth-form');
  const authInput = document.getElementById('recovery-password');
  const authError = document.getElementById('auth-error');
  const authSubmit = document.getElementById('auth-submit');
  const report = {};
  let toastTimer = null;
  let taskQueue = Promise.resolve();
  let activeActionButton = null;
  let recoveryStarted = false;
  let healthTimer = null;
  let lockoutTimer = null;
  let lockoutUntil = 0;
  let accessInfo = { mode: 'live', bootRecovery: false, fullAccess: false, rootTerminal: false, emergency: false };
  let terminalState = null;

  function errorText(error) {
    return error && error.message ? error.message : t('Request failed');
  }
  function notify(message, kind = 'info', { sticky = false, timeout } = {}) {
    clearTimeout(toastTimer);
    notice.replaceChildren();
    notice.dataset.kind = kind;
    if (!message) { notice.hidden = true; return; }
    const iconName = kind === 'error' ? 'error' : kind === 'warning' ? 'alert' : kind === 'success' ? 'check' : kind === 'busy' ? 'spinner' : 'info';
    notice.append(svgIcon(iconName, kind === 'busy' ? 'toast-icon spin' : 'toast-icon'));
    el('span', message, notice);
    notice.hidden = false;
    if (!sticky) toastTimer = setTimeout(() => { notice.hidden = true; }, timeout ?? (kind === 'error' ? 8000 : 4500));
  }
  function setHealth(level, label) {
    if (!healthChip) return;
    healthChip.dataset.level = level;
    if (healthChipLabel) healthChipLabel.textContent = label;
  }
  function updateClock() {
    if (!headerClock) return;
    const now = new Date();
    headerClock.textContent = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    headerClock.dateTime = now.toISOString();
    headerClock.title = now.toLocaleString();
  }
  async function api(path, body, method) {
    let response;
    try {
      response = await fetch(path, {
        credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(20000),
        method: method || (body === undefined ? 'GET' : 'POST'),
        headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body)
      });
    } catch (error) {
      const failure = new Error(error && error.name === 'TimeoutError' ? t('The request timed out.') : t('Connection failed'));
      failure.status = 0;
      throw failure;
    }
    if (!response.ok) {
      if (
        response.status === 401 &&
        path.startsWith('/api/v1/recovery/') &&
        !['/api/v1/recovery/auth', '/api/v1/recovery/lock'].includes(path)
      ) {
        lockRecovery(true);
      }
      const failure = new Error(response.status === 401 ? t('Please sign in.') : `${response.status === 429 ? t('Too many requests. Try again shortly.') : `${t('Request failed')} (${response.status})`}`);
      failure.status = response.status;
      throw failure;
    }
    return response.status === 204 ? null : response.json();
  }
  function run(task, message) {
    const next = taskQueue.then(async () => {
      notify(message || t('Working…'), 'busy', { sticky: true });
      try {
        await task();
        if (notice.dataset.kind === 'busy') notify('', 'info');
      } catch (error) {
        notify(errorText(error), 'error', { sticky: true });
      }
    });
    taskQueue = next.catch(() => undefined);
    return next;
  }
  function confirmAction(title, description, options = {}) {
    const { confirmLabel = t('Continue'), tone = 'warning' } = options;
    return new Promise(resolve => {
      const previous = document.activeElement;
      const fallback = activeActionButton && activeActionButton.isConnected ? activeActionButton : null;
      const dialog = el('dialog', null, document.body);
      dialog.className = `dialog dialog--${tone}`;
      const body = el('div', null, dialog); body.className = 'dialog__body';
      const badge = el('div', null, body); badge.className = 'dialog__icon';
      badge.append(svgIcon(tone === 'danger' ? 'alert' : tone === 'info' ? 'info' : 'alert'));
      const heading = el('h2', title, body);
      heading.id = `confirmation-title-${Date.now()}`;
      dialog.setAttribute('aria-labelledby', heading.id);
      el('p', description || t('The app connection will be interrupted. Unsaved work may be lost.'), body);
      const actions = el('div', null, dialog); actions.className = 'dialog__actions';
      const cancel = makeButton(actions, t('Cancel'), { variant: 'secondary' });
      const accept = makeButton(actions, confirmLabel, { variant: tone === 'danger' ? 'danger' : 'primary', iconName: tone === 'danger' ? 'alert' : 'check' });
      let accepted = false;
      cancel.addEventListener('click', () => dialog.close());
      accept.addEventListener('click', () => { accepted = true; dialog.close(); });
      dialog.addEventListener('close', () => {
        dialog.remove();
        const restorable = previous && previous.isConnected && previous !== document.body && !previous.disabled && typeof previous.focus === 'function' ? previous : null;
        if (restorable) restorable.focus({ preventScroll: true });
        else window.setTimeout(() => {
          if (fallback && fallback.isConnected && !fallback.disabled) fallback.focus({ preventScroll: true });
        }, 0);
        resolve(accepted);
      }, { once: true });
      if (notice.dataset.kind === 'busy') { clearTimeout(toastTimer); notice.hidden = true; }
      dialog.showModal();
      cancel.focus();
    });
  }

  async function waitForServiceRestart(service, action) {
    await new Promise(resolve => setTimeout(resolve, 2500));
    const deadline = Date.now() + 90000;
    if (service === 'all' || service === 'platform') {
      while (Date.now() < deadline) {
        await new Promise(resolve => setTimeout(resolve, 1500));
        try {
          const response = await fetch('/api/v1/recovery/auth', { credentials: 'same-origin', cache: 'no-store' });
          if (response.ok) { location.reload(); return; }
        } catch (error) { /* platform is restarting */ }
      }
      notify(t('The device is taking longer than expected. Reload this page when it is ready.'), 'warning', { sticky: true });
      return;
    }
    while (Date.now() < deadline) {
      await new Promise(resolve => setTimeout(resolve, 1500));
      let status;
      try { status = await api('/api/v1/recovery/host'); } catch (error) { continue; }
      const job = status && status.job;
      if (job && job.action === action && job.state !== 'running') {
        refreshOpenWindows();
        return;
      }
    }
    notify(t('The service is taking longer than expected. Refresh to check its state.'), 'warning', { sticky: true });
  }
  async function waitForPlatformRestart() {
    await new Promise(resolve => setTimeout(resolve, 1800));
    const deadline = Date.now() + 90000;
    while (Date.now() < deadline) {
      await new Promise(resolve => setTimeout(resolve, 1500));
      try {
        const response = await fetch('/api/v1/recovery/auth', { credentials: 'same-origin', cache: 'no-store' });
        if (!response.ok) continue;
        const info = await response.json();
        if (info && info.emergency !== true) { location.reload(); return; }
      } catch (error) { /* platform and guard are switching back */ }
    }
    notify(t('The device is taking longer than expected. Reload this page when it is ready.'), 'warning', { sticky: true });
  }
  async function startPlatform() {
    if (!await confirmAction(t('Start platform service?'), t('The platform service is not running. Starting it restores the normal rumahl OS web interface and the full Recovery Environment.'), { confirmLabel: t('Start platform service'), tone: 'warning' })) {
      notify(t('Cancelled.'), 'info');
      return;
    }
    const result = await api('/api/v1/recovery/host', { action: 'start-platform' });
    if (!result || !result.accepted) throw new Error(t('Operation was not accepted.'));
    notify(t('Starting the platform service…'), 'info', { sticky: true });
    await waitForPlatformRestart();
  }
  function serviceRestartAction(service, title, description, confirmLabel) {
    return async () => {
      if (!await confirmAction(title, description, { confirmLabel, tone: 'warning' })) {
        notify(t('Cancelled.'), 'info');
        return;
      }
      const request = service === 'all'
        ? { action: 'restart-services' }
        : { action: 'restart-service', service };
      const result = await api('/api/v1/recovery/host', request);
      if (!result || !result.accepted) throw new Error(t('Operation was not accepted.'));
      if (service === 'all' || service === 'platform') {
        notify(t('Restart requested. This page reloads when the device is ready.'), 'info', { sticky: true });
      } else {
        notify(t('Restart requested. The view refreshes when the service is back.'), 'info');
      }
      void waitForServiceRestart(service, request.action);
    };
  }
  function serviceBadgeState(state) {
    if (state === 'failed') return 'error';
    if (state === 'unknown') return 'warning';
    return ['running', 'stopped', 'disabled'].includes(state) ? state : 'warning';
  }

  // Small DOM builders shared by the recovery tools.
  function host(id) {
    const node = document.getElementById(id);
    node.replaceChildren(); node.hidden = false;
    return node;
  }
  function group(parent, title, description, options = {}) {
    const section = el('section', null, parent); section.className = 'app-group';
    if (options.id) section.id = options.id;
    const head = el('div', null, section); head.className = 'app-group__head';
    const heading = el('div', null, head); heading.className = 'app-group__heading';
    el('h2', title, heading);
    if (description) el('p', description, heading).className = 'group-description';
    if (options.meta != null && options.meta !== '') {
      const meta = el('span', String(options.meta), head); meta.className = 'app-group__meta';
    }
    return section;
  }
  function facts(parent, pairs) {
    const list = el('dl', null, parent); list.className = 'facts';
    pairs.forEach(([label, value]) => {
      const item = el('div', null, list);
      el('dt', label, item);
      el('dd', value == null || value === '' ? '—' : String(value), item);
    });
    return list;
  }
  function stateLabel(value) {
    const labels = { running: t('Running'), stopped: t('Stopped'), unknown: t('Not checked'), disabled: t('Unavailable'), warning: t('Warning'), error: t('Error'), information: t('Normal') };
    return labels[value] || value;
  }
  function statusBadge(parent, value, label) {
    const badge = el('span', label || stateLabel(value), parent);
    badge.className = 'state-badge'; badge.dataset.state = value;
    return badge;
  }
  function setBadge(badge, value, label) {
    badge.textContent = label || stateLabel(value);
    badge.dataset.state = value;
    badge.title = '';
  }
  function emptyState(parent, text, iconName = 'check') {
    const node = el('p', null, parent); node.className = 'empty-state';
    node.append(svgIcon(iconName), el('span', text));
    return node;
  }
  function callout(parent, kind, message, options = {}) {
    const box = el('div', null, parent); box.className = `callout callout--${kind}`;
    box.append(svgIcon(kind === 'error' ? 'error' : kind === 'warning' ? 'alert' : kind === 'success' ? 'check' : 'info'));
    const body = el('div', null, box); body.className = 'callout__body';
    if (options.title) el('strong', options.title, body);
    if (message) el('p', message, body);
    if (options.action) options.action(body);
    return box;
  }
  function makeButton(parent, label, { iconName, variant = 'secondary', small = false, title } = {}) {
    const node = el('button', null, parent); node.type = 'button';
    node.className = `btn btn--${variant}${small ? ' btn--sm' : ''}`;
    if (iconName) node.append(svgIcon(iconName, 'btn-icon'));
    el('span', label, node).className = 'btn-label';
    if (title) node.title = title;
    return node;
  }
  function plainButton(parent, label, onClick, options = {}) {
    const node = makeButton(parent, label, options);
    node.addEventListener('click', event => {
      const result = onClick(event);
      if (result && typeof result.catch === 'function') result.catch(error => notify(errorText(error), 'error', { sticky: true }));
    });
    return node;
  }
  function actionButton(parent, label, action, options = {}) {
    const node = makeButton(parent, label, options);
    node.addEventListener('click', async () => {
      node.disabled = true;
      activeActionButton = node;
      try {
        await run(action, options.working || t('Working…'));
      } finally {
        activeActionButton = null;
        if (!node.closest('[data-maintenance-pending]')) node.disabled = false;
      }
    });
    return node;
  }
  function bytes(value) {
    if (typeof value !== 'number' || !Number.isFinite(value)) return '—';
    if (value >= 1099511627776) return `${(value / 1099511627776).toFixed(1)} TB`;
    if (value >= 1073741824) return `${(value / 1073741824).toFixed(1)} GB`;
    if (value >= 1048576) return `${Math.round(value / 1048576)} MB`;
    if (value >= 1024) return `${Math.round(value / 1024)} KB`;
    return `${Math.max(0, Math.round(value))} B`;
  }
  function formatUptime(seconds) {
    if (typeof seconds !== 'number' || !Number.isFinite(seconds)) return '—';
    const whole = Math.max(0, Math.floor(seconds));
    const days = Math.floor(whole / 86400);
    const hours = Math.floor((whole % 86400) / 3600);
    const minutes = Math.floor((whole % 3600) / 60);
    if (days > 0) return `${days} d ${hours} h`;
    if (hours > 0) return `${hours} h ${minutes} min`;
    return `${minutes} min`;
  }
  function usageBar(parent, percent, level, label) {
    const usage = el('div', null, parent); usage.className = 'usage';
    usage.dataset.level = level || 'information';
    const head = el('div', null, usage); head.className = 'usage__head';
    el('span', label || t('Used'), head);
    el('strong', percent == null ? '—' : `${percent}%`, head);
    const track = el('div', null, usage); track.className = 'usage__track';
    track.setAttribute('role', 'progressbar');
    track.setAttribute('aria-valuemin', '0');
    track.setAttribute('aria-valuemax', '100');
    track.setAttribute('aria-label', `${t('Storage usage')}${percent == null ? '' : `: ${percent}%`}`);
    if (percent != null && Number.isFinite(percent)) track.setAttribute('aria-valuenow', String(Math.max(0, Math.min(100, percent))));
    const fill = el('div', null, track); fill.className = 'usage__fill';
    fill.style.setProperty('--value', `${percent != null && Number.isFinite(percent) ? Math.max(0, Math.min(100, percent)) : 0}%`);
    return usage;
  }
  function problemCopy(problem) {
    const id = problem.id;
    const title = problem.title || '';
    const detail = problem.detail || '';
    if (id === 'app-check') return { title: t('App services could not be checked'), detail: t('The app catalog is unavailable or access was denied.') };
    if (id === 'audit') return { title: t('The activity log is unavailable'), detail: t('The audit store is not connected. Check the platform service configuration.') };
    if (id === 'apps') return { title: t('The app runtime is unavailable'), detail: t('The supervisor is not connected. Reloading the desktop will not fix this.') };
    if (id === 'sensors') {
      if (title === 'Critical resource pressure') return { title: t('Critical resource pressure'), detail: t('CPU load, memory or temperature is at a critical level.') };
      return { title: t('High resource pressure'), detail: title === 'High resource pressure' ? t('A resource is running high and should be watched.') : t('Check the resource readings and the current load.') };
    }
    if (id === 'storage') {
      const match = /The root filesystem is ([0-9.]+)% full\./.exec(detail);
      return {
        title: title === 'The disk is almost full' ? t('The disk is almost full') : t('The disk is filling up'),
        detail: match ? t('The root filesystem is {percent}% full.').replace('{percent}', match[1]) : (detail || t('Check disk usage. No files are deleted automatically.'))
      };
    }
    if (id === 'app-service') {
      const details = { 'Always-on service is stopped': t('Always-on service is stopped'), 'Service status unavailable or denied': t('Status unavailable or access denied') };
      return { title, detail: details[detail] || detail };
    }
    if (id === 'app-crashes') return { title: t('Apps stopped unexpectedly'), detail };
    if (id === 'safe-mode') return { title: t('Repeated app crashes'), detail: t('Safe mode keeps third-party apps stopped so the system can stabilise.') };
    if (id === 'platform') return { title: title || t('The platform service is not running'), detail: detail || t('The normal rumahl OS web interface is unavailable until the platform service starts again.') };
    return { title: title || t('Unknown finding'), detail };
  }
  function renderFinding(parent, problem) {
    const copy = problemCopy(problem);
    const row = el('div', null, parent); row.className = 'finding';
    const head = el('div', null, row); head.className = 'finding__head';
    const severity = problem.severity === 'error' ? 'error' : problem.severity === 'information' ? 'information' : 'warning';
    statusBadge(head, severity);
    el('strong', copy.title, head).className = 'finding__title';
    if (copy.detail) el('p', copy.detail, row);
    const actions = el('div', null, row); actions.className = 'finding__actions';
    let count = 0;
    if (problem.fix === 'self-heal') {
      actionButton(actions, t('Repair app services'), repair, { iconName: 'wrench', small: true }); count += 1;
    } else if (problem.fix === 'open-storage') {
      plainButton(actions, t('Open storage'), () => openWindow('storage'), { iconName: 'storage', small: true }); count += 1;
    } else if (problem.fix === 'open-settings') {
      plainButton(actions, t('Open recovery settings'), () => { openWindow('system').then(scrollToRecoverySettings); }, { iconName: 'system', small: true }); count += 1;
    } else if (problem.fix === 'restart-apps') {
      plainButton(actions, t('Open apps & services'), () => openWindow('diagnostics'), { iconName: 'apps', small: true }); count += 1;
    } else if (problem.fix === 'repair-platform') {
      actionButton(actions, t('Start platform service'), () => startPlatform(), { iconName: 'play', small: true }); count += 1;
    }
    if (!count) actions.remove();
    return row;
  }

  async function diagnose(keepRepair = false) {
    const keys = ['diagnostics', 'status', 'sensors', 'storage', 'settings'];
    const results = await Promise.allSettled([
      ...keys.map(key => api(`/api/v1/recovery/${key}`)),
      api('/api/v1/recovery/host')
    ]);
    if (!keepRepair) delete report.repair;
    const primaryKeys = ['diagnostics', 'status', 'sensors', 'storage'];
    const primary = results.slice(0, 4);
    const values = {};
    const primaryErrors = {};
    keys.forEach((key, index) => {
      const result = results[index];
      if (result.status === 'fulfilled') {
        values[key] = result.value;
        report[key] = result.value;
      } else {
        values[key] = null;
        report[key] = { error: errorText(result.reason) };
        if (index < 4) primaryErrors[key] = errorText(result.reason);
      }
    });
    const hostResult = results[5];
    const hostStatus = hostResult.status === 'fulfilled'
      ? { ok: true, ...hostResult.value }
      : { ok: false, error: hostResult.reason && hostResult.reason.status === 503
          ? t('The host maintenance service is not available. On the development server, host maintenance requires a rumahl OS image.')
          : t('Host actions are unavailable on this device.') };
    values.host = hostStatus;
    report.host = hostStatus;
    report.checkedAt = new Date().toISOString();
    const node = host('overview-host');
    if (!node) return;
    if (accessInfo.emergency) {
      callout(node, 'error', t('rumahl OS is not running. The Live Recovery Environment has taken over so the system can be repaired.'), { title: t('Live Recovery Environment active') });
    }
    const fulfilled = primary.filter(result => result.status === 'fulfilled').length;
    const incomplete = fulfilled < primary.length;
    const unauthorized = primary.every(result => result.status === 'rejected' && result.reason && result.reason.status === 401);
    const problems = values.diagnostics && Array.isArray(values.diagnostics.problems) ? values.diagnostics.problems : [];
    const now = new Date();
    const time = now.toLocaleTimeString();
    let health, title, summary;
    if (unauthorized) {
      health = 'warning'; title = t('Checks incomplete'); summary = t('Please sign in.');
    } else if (incomplete) {
      health = 'warning'; title = t('Checks incomplete'); summary = t('At least one check was unavailable. The results are incomplete.');
    } else if (problems.length) {
      health = problems.some(problem => problem.severity === 'error') ? 'error' : 'warning';
      title = t('Your system needs attention');
      summary = `${problems.length} ${t('findings · Last checked: ')}${time}`;
    } else {
      health = 'ok'; title = t('Basic checks completed');
      summary = `${t('No findings')} · ${t('Last checked')}: ${time}`;
    }
    if (health === 'ok') setHealth('ok', t('All clear'));
    else setHealth(health === 'error' ? 'error' : 'warning', t('Needs attention'));

    const card = el('section', null, node); card.className = 'health-card'; card.dataset.health = health;
    const cardIcon = el('div', null, card); cardIcon.className = 'health-card__icon';
    cardIcon.append(svgIcon(health === 'ok' ? 'check' : health === 'error' ? 'error' : 'alert'));
    const copy = el('div', null, card); copy.className = 'health-card__copy';
    el('strong', title, copy); el('p', summary, copy);
    const cardActions = el('div', null, card); cardActions.className = 'health-card__actions';
    plainButton(cardActions, t('Check again'), () => loadWindow('control'), { iconName: 'refresh', variant: 'primary' });
    plainButton(cardActions, t('Download diagnostic report'), download, { iconName: 'download' });

    if (!unauthorized && incomplete) {
      callout(node, 'warning', t('At least one check was unavailable. The results are incomplete.'), {
        title: t('Checks incomplete'),
        action: body => {
          const link = el('a', t('Sign in'), body); link.href = '/login'; link.className = 'btn btn--sm';
        }
      });
    }
    if (values.settings && values.settings.safeMode) {
      callout(node, 'warning', t('Safe mode is active: new app starts are blocked.'), {
        title: t('Safe mode'),
        action: body => {
          plainButton(body, t('Open recovery settings'), () => { openWindow('system').then(scrollToRecoverySettings); }, { iconName: 'system', small: true });
        }
      });
    }

    const quick = group(node, t('Recovery actions'), t('Restart network services or recover this device without opening another tool.'));
    const quickActions = el('div', null, quick); quickActions.className = 'app-actions';
    if (hostStatus.ok) {
      const platformState = hostStatus.services && hostStatus.services.platform;
      if (platformState === 'failed' || platformState === 'stopped' || accessInfo.emergency) {
        actionButton(quickActions, t('Start platform service'), () => startPlatform(), { iconName: 'play', small: true, variant: 'primary' });
      }
      actionButton(quickActions, t('Restart network services'), serviceRestartAction('network', t('Restart network services?'), t('Network connections are briefly interrupted. The device may be reachable again afterwards.'), t('Restart network services')), { iconName: 'network', small: true });
      actionButton(quickActions, t('Restart in safe mode'), () => maintenance(quick, { action: 'reboot', safeMode: true }, t('Restart in safe mode?'), t('All apps will stop. The next boot leaves the app supervisor and container engine disabled. Safe mode remains active until a normal restart.'), { confirmLabel: t('Restart in safe mode'), tone: 'warning' }), { iconName: 'shield', small: true });
    } else {
      el('p', t('Host actions are unavailable on this device.'), quick).className = 'group-description';
    }
    plainButton(quickActions, t('Open backups'), () => openWindow('backups'), { iconName: 'backups', small: true, variant: 'ghost' });

    const layout = el('div', null, node); layout.className = 'overview-layout';
    const mainColumn = el('div', null, layout); mainColumn.className = 'overview-main';
    const sideColumn = el('div', null, layout); sideColumn.className = 'overview-side';

    const findings = group(mainColumn, t('Findings'), null, { meta: !incomplete ? String(problems.length) : null });
    if (unauthorized) {
      callout(findings, 'warning', t('Please sign in to run the checks.'), {
        action: body => { const link = el('a', t('Sign in'), body); link.href = '/login'; link.className = 'btn btn--sm'; }
      });
    } else if (incomplete) {
      primaryKeys.forEach((key, index) => {
        if (primary[index].status === 'rejected') {
          const labels = { diagnostics: t('System check'), status: t('Platform'), sensors: t('Resources'), storage: t('Storage') };
          callout(findings, 'error', `${labels[key]}: ${errorText(primary[index].reason)}`);
        }
      });
    } else if (!problems.length) {
      emptyState(findings, t('No problems detected by these checks.'), 'check');
    } else {
      problems.forEach(problem => renderFinding(findings, problem));
    }

    if (report.repair) {
      const resultsGroup = group(mainColumn, t('Repair results'), null);
      const result = report.repair;
      const outcomes = { success: t('Repaired'), skipped: t('Skipped'), failure: t('Failed') };
      const messages = {
        'already running': t('Already running'), 'safe mode enabled': t('Safe mode enabled'),
        'service started': t('Service started'), 'service could not be started': t('Service could not be started'),
        'runtime status unavailable or denied': t('Status unavailable or access denied'), 'app disabled': t('App disabled')
      };
      if (!result.actions || !result.actions.length) emptyState(resultsGroup, t('No repairable app services found.'), 'info');
      else result.actions.forEach(actionItem => {
        const row = el('div', null, resultsGroup); row.className = 'service-row service-row--plain';
        const info = el('div', null, row); info.className = 'service-row__main';
        el('span', actionItem.appId, info).className = 'row__title';
        el('span', `${outcomes[actionItem.outcome] || actionItem.outcome} — ${messages[actionItem.detail] || actionItem.detail}`, info).className = 'service-row__meta';
        const outcome = actionItem.outcome === 'failure' ? 'error' : actionItem.outcome === 'success' ? 'information' : actionItem.outcome === 'skipped' ? 'disabled' : 'warning';
        statusBadge(row, outcome, outcomes[actionItem.outcome] || actionItem.outcome);
      });
    }

    const checks = group(sideColumn, t('System checks'), null, { meta: `${fulfilled} / ${primary.length}` });
    const checkMeta = checks.querySelector('.app-group__meta'); if (checkMeta) checkMeta.title = t('Checks available');
    const checkLabels = { platform: t('Platform service'), renderer: t('Renderer'), audit: t('Activity log'), apps: t('App supervisor'), sensors: t('Resources') };
    if (values.status && Array.isArray(values.status.checks)) {
      values.status.checks.forEach(check => {
        const row = el('div', null, checks); row.className = 'service-row service-row--plain';
        const label = el('div', null, row); label.className = 'service-row__main';
        el('span', checkLabels[check.id] || check.id, label).className = 'row__title';
        const state = check.state === 'ok' ? 'information' : ['warning', 'error', 'disabled'].includes(check.state) ? check.state : 'warning';
        statusBadge(row, state);
      });
    } else if (!values.status) {
      callout(checks, 'error', primaryErrors.status || t('Unavailable'));
    } else {
      emptyState(checks, t('No checks possible.'), 'info');
    }

    const resources = group(sideColumn, t('Resource readings'));
    if (!values.sensors) {
      callout(resources, 'error', primaryErrors.sensors || t('Unavailable'));
    } else if (Array.isArray(values.sensors.metrics) && values.sensors.metrics.length) {
      const metricLabels = { Memory: t('Memory'), 'CPU load': t('CPU load'), Temperature: t('Temperature') };
      values.sensors.metrics.forEach(metric => {
        const row = el('div', null, resources); row.className = 'metric-row';
        el('span', metricLabels[metric.label] || metric.label, row);
        el('strong', metric.value == null ? '—' : `${metric.value}${metric.unit || ''}`, row);
        const level = ['information', 'warning', 'error'].includes(metric.level) ? metric.level : 'warning';
        statusBadge(row, level);
      });
    } else {
      emptyState(resources, t('Unavailable'), 'info');
    }

    const storageGroup = group(sideColumn, t('Storage usage'));
    if (!values.storage) {
      callout(storageGroup, 'error', primaryErrors.storage || t('Unavailable'));
    } else {
      const storage = values.storage;
      const percent = typeof storage.percent === 'number' && Number.isFinite(storage.percent) ? storage.percent : null;
      const level = storage.level || (percent != null && percent >= 90 ? 'error' : percent != null && percent >= 75 ? 'warning' : 'information');
      usageBar(storageGroup, percent, level, `${t('Used')}${storage.mount ? ` · ${storage.mount}` : ''}`);
      const foot = el('div', null, storageGroup); foot.className = 'usage__facts';
      el('span', `${t('Available')}: ${bytes(storage.available)}`, foot);
      el('span', `${t('Capacity')}: ${bytes(storage.total)}`, foot);
      const actions = el('div', null, storageGroup); actions.className = 'app-group__foot';
      plainButton(actions, t('Open storage'), () => openWindow('storage'), { iconName: 'storage', small: true, variant: 'ghost' });
    }
  }
  function download() {
    const url = URL.createObjectURL(new Blob([JSON.stringify(report, null, 2)], { type: 'application/json' }));
    const link = el('a'); link.href = url; link.download = 'rumahl-rre-diagnostics.json'; link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    notify(t('Diagnostic report exported.'), 'success');
  }
  async function repair() {
    const result = await api('/api/v1/recovery/self-heal', {});
    report.repair = result;
    await diagnose(true);
    const message = !result.ok ? t('Some repairs failed.') : result.actions.some(action => action.outcome === 'success') ? t('Stopped app services started.') : t('No automatic change needed or possible.');
    notify(message, result.ok ? 'success' : 'error', { sticky: !result.ok });
  }

  async function components() {
    const [componentsResult, catalogResult, crashesResult, hostResult] = await Promise.allSettled([
      api('/api/v1/recovery/components'),
      api('/api/v1/recovery/apps'),
      api('/api/v1/recovery/crashes'),
      api('/api/v1/recovery/host')
    ]);
    if (componentsResult.status !== 'fulfilled') throw componentsResult.reason;
    const node = host('recovery-detail');
    const hostServices = hostResult.status === 'fulfilled'
      && hostResult.value && hostResult.value.services && typeof hostResult.value.services === 'object'
      ? hostResult.value.services : null;
    const systemGroup = group(node, t('System services'), null);
    const componentLabels = {
      shell: t('Shell'), platform: t('Platform service'), renderer: t('Renderer'),
      audit: t('Activity log'), apps: t('App supervisor'),
      monitor: t('System Monitor'), diagnostics: t('Diagnostics'),
      accounts: t('Account Sync'), updates: 'rumahl Update Service',
      docker: t('Container runtime'), network: t('Network services')
    };
    const componentsList = componentsResult.value.components.map(component => {
      const state = hostServices && ['renderer', 'apps', 'platform'].includes(component.id) && hostServices[component.id]
        ? hostServices[component.id] : component.state;
      return { ...component, state };
    });
    if (hostServices) {
      if (!componentsList.some(component => component.id === 'docker')) {
        componentsList.push({ id: 'docker', kind: 'service', state: hostServices.docker || 'unknown', restartable: true });
      }
      if (!componentsList.some(component => component.id === 'network')) {
        componentsList.push({ id: 'network', kind: 'service', state: hostServices.network || 'unknown', restartable: true });
      }
    }
    componentsList.forEach(component => {
      const platformDown = component.id === 'platform' && (component.state === 'failed' || component.state === 'stopped');
      const hasActions = platformDown || component.id === 'shell' || (hostServices && ['docker', 'network'].includes(component.id));
      const row = el('div', null, systemGroup); row.className = hasActions ? 'service-row' : 'service-row service-row--plain';
      const info = el('div', null, row); info.className = 'service-row__main';
      el('span', componentLabels[component.id] || component.id, info).className = 'row__title';
      if (component.usage && (component.usage.memoryBytes != null || component.usage.cpuPercent != null)) {
        const parts = [];
        if (component.usage.memoryBytes != null) parts.push(`${t('Memory')}: ${bytes(component.usage.memoryBytes)}`);
        if (component.usage.cpuPercent != null) parts.push(`${t('CPU load')}: ${component.usage.cpuPercent}%`);
        if (parts.length) el('span', parts.join(' · '), info).className = 'service-row__meta';
      }
      statusBadge(row, serviceBadgeState(component.state));
      if (!hasActions) return;
      const actions = el('div', null, row); actions.className = 'service-row__actions';
      if (component.id === 'shell') {
        plainButton(actions, t('Open desktop'), () => { location.href = '/'; }, { iconName: 'exit', small: true });
      }
      if (platformDown) {
        actionButton(actions, t('Start platform service'), () => startPlatform(), { iconName: 'play', small: true, variant: 'primary' });
      }
      if (hostServices) {
        if (component.id === 'docker') {
          actionButton(actions, t('Restart container runtime'), serviceRestartAction('docker', t('Restart container runtime?'), t('All app containers stop and start again. Unsaved work in apps may be lost.'), t('Restart container runtime')), { iconName: 'restart', small: true });
        } else if (component.id === 'network') {
          actionButton(actions, t('Restart network services'), serviceRestartAction('network', t('Restart network services?'), t('Network connections are briefly interrupted. The device may be reachable again afterwards.'), t('Restart network services')), { iconName: 'restart', small: true });
        }
      }
    });
    const note = el('p', null, systemGroup); note.className = 'group-note';
    note.append(svgIcon('info'), el('span', hostServices
      ? t('Service restarts use host maintenance and can briefly interrupt apps.')
      : t('Service restart actions are unavailable on this device.')));

    const appsGroup = group(node, t('Installed applications'), null, { meta: catalogResult.status === 'fulfilled' ? String(catalogResult.value.apps.length) : null });
    if (catalogResult.status !== 'fulfilled') {
      callout(appsGroup, 'error', errorText(catalogResult.reason));
    } else {
      const apps = catalogResult.value.apps;
      if (!apps.length) {
        emptyState(appsGroup, t('No accessible apps.'), 'info');
      } else {
        const toolbar = el('div', null, appsGroup); toolbar.className = 'group-toolbar';
        const searchField = el('div', null, toolbar); searchField.className = 'search-field';
        searchField.append(svgIcon('search'));
        const search = el('input', null, searchField); search.type = 'search'; search.className = 'app-search';
        search.placeholder = t('Filter apps…'); search.setAttribute('aria-label', t('Filter apps'));
        const appType = app => app.lifecycle === 'always-on' ? t('Background service') : app.launchable ? t('Application') : t('System component');
        const states = await Promise.all(apps.map(async app => {
          if (!app.launchable && app.lifecycle !== 'always-on') return { ok: true, state: 'builtin' };
          try {
            const runtime = await api(`/api/v1/recovery/apps/${encodeURIComponent(app.id)}/runtime?installationId=${encodeURIComponent(app.installationId)}`);
            return { ok: true, state: runtime.state };
          } catch (error) {
            return { ok: false, error };
          }
        }));
        const appRows = [];
        const noMatches = el('p', t('No matching apps.'), appsGroup); noMatches.className = 'empty-state'; noMatches.hidden = true;
        search.addEventListener('input', () => {
          const query = search.value.trim().toLocaleLowerCase();
          let visible = 0;
          appRows.forEach(item => {
            item.row.hidden = Boolean(query) && !item.text.includes(query);
            if (!item.row.hidden) visible += 1;
          });
          noMatches.hidden = visible > 0;
        });
        apps.forEach((app, index) => {
          const state = states[index];
          const row = el('div', null, appsGroup); row.className = 'app-row';
          appRows.push({ row, text: `${app.title} ${app.id} ${appType(app)}`.toLocaleLowerCase() });
          const head = el('div', null, row); head.className = 'app-row__head';
          el('strong', app.title, head).className = 'app-row__title';
          let badge;
          if (state.ok && state.state === 'builtin') badge = statusBadge(head, 'disabled', t('Built-in'));
          else if (state.ok) badge = statusBadge(head, state.state);
          else { badge = statusBadge(head, 'error', t('Status unavailable')); badge.title = errorText(state.error); }
          el('p', `${app.id} · ${app.version ? `${t('Version')} ${app.version} · ` : ''}${appType(app)}`, row).className = 'app-row__meta';
          const controllable = app.launchable || app.lifecycle === 'always-on';
          if (!controllable) return;
          const commands = el('div', null, row); commands.className = 'app-actions';
          const path = `/api/v1/recovery/apps/${encodeURIComponent(app.id)}/runtime`;
          for (const action of ['start', 'stop', 'restart']) {
            const label = ({ start: t('Start'), stop: t('Stop'), restart: t('Restart') })[action];
            actionButton(commands, label, async () => {
              if (action !== 'start') {
                const heading = `${app.title}: ${action === 'stop' ? t('Stop') : t('Restart')}?`;
                const ok = await confirmAction(heading, t('The app connection will be interrupted. Unsaved work may be lost.'), {
                  confirmLabel: action === 'stop' ? t('Stop') : t('Restart'), tone: 'warning'
                });
                if (!ok) { notify(t('Cancelled.'), 'info'); return; }
              }
              try {
                const result = action === 'restart'
                  ? await api('/api/v1/recovery/restart', { target: 'app', appId: app.id, installationId: app.installationId })
                  : await api(path, { action, installationId: app.installationId });
                const nextState = result && result.state ? result.state : action === 'stop' ? 'stopped' : 'running';
                setBadge(badge, nextState);
                notify(`${app.title}: ${stateLabel(nextState)}`, 'success');
              } catch (error) {
                setBadge(badge, 'error', t('Status unavailable'));
                badge.title = errorText(error);
                throw error;
              }
            }, { iconName: action === 'start' ? 'play' : action === 'stop' ? 'stop' : 'restart', small: true });
          }
        });
      }
    }

    const crashes = group(node, t('Crash history'), t('Apps that stopped unexpectedly or became unresponsive, from the activity log. Disabled apps are never restarted automatically.'), {
      meta: crashesResult.status === 'fulfilled' ? String(crashesResult.value.apps.length) : null
    });
    if (crashesResult.status !== 'fulfilled') {
      callout(crashes, 'error', errorText(crashesResult.reason));
    } else {
      const entries = crashesResult.value.apps;
      if (!entries.length) {
        emptyState(crashes, t('No crashed or unresponsive apps in the activity log.'), 'check');
      } else {
        const catalog = catalogResult.status === 'fulfilled' ? catalogResult.value.apps : [];
        const byId = new Map(catalog.map(app => [app.id, app]));
        const disabled = new Set(crashesResult.value.disabled || []);
        entries.forEach(entry => {
          const app = byId.get(entry.appId);
          const isDisabled = disabled.has(entry.appId);
          const row = el('div', null, crashes); row.className = 'app-row';
          const head = el('div', null, row); head.className = 'app-row__head';
          el('strong', app ? app.title : entry.appId, head).className = 'app-row__title';
          if (isDisabled) statusBadge(head, 'disabled', t('Disabled'));
          const parts = [`${entry.crashes} ${t('crashes')}`, `${entry.unresponsive} ${t('unresponsive')}`];
          if (entry.launchFailed) parts.push(`${entry.launchFailed} ${t('launch failures')}`);
          el('p', `${entry.appId} · ${parts.join(' · ')}`, row).className = 'app-row__meta';
          if (entry.last) el('p', `${t('Last')}: ${new Date(entry.last * 1000).toLocaleString()}`, row).className = 'app-row__meta';
          if (!app) return;
          const commands = el('div', null, row); commands.className = 'app-actions';
          actionButton(commands, t('Restart'), async () => {
            await api('/api/v1/recovery/restart', { target: 'app', appId: app.id, installationId: app.installationId });
            notify(`${app.title}: ${t('restarted')}`, 'success');
          }, { iconName: 'restart', small: true });
          actionButton(commands, isDisabled ? t('Enable') : t('Disable'), async () => {
            if (!isDisabled) {
              const ok = await confirmAction(`${app.title}: ${t('disable')}?`, t('The app will be stopped and no longer restarted automatically.'), {
                confirmLabel: t('Disable'), tone: 'warning'
              });
              if (!ok) { notify(t('Cancelled.'), 'info'); return; }
            }
            await api('/api/v1/recovery/quarantine', { appId: app.id, installationId: app.installationId, disabled: !isDisabled });
            notify(`${app.title}: ${isDisabled ? t('enabled') : t('disabled')}`, 'success');
            loadWindow('diagnostics');
          }, { iconName: isDisabled ? 'check' : 'stop', small: true, variant: isDisabled ? 'secondary' : 'danger' });
        });
      }
    }
  }

  async function disks() {
    const data = await api('/api/v1/recovery/disks');
    const node = host('disks-host');
    const devicesGroup = group(node, t('Disks & partitions'), t('Detected disks and partitions reported by the host.'), { meta: data.devices.length ? String(data.devices.length) : null });
    if (!data.devices.length) {
      emptyState(devicesGroup, t('No disks reported by the host.'), 'info');
    } else {
      data.devices.forEach(device => {
        const isPart = device.kind === 'part';
        const row = el('div', null, devicesGroup); row.className = `device-row${isPart ? ' device-row--part' : ''}`;
        const head = el('div', null, row); head.className = 'device-row__head';
        const title = el('div', null, head); title.className = 'device-row__title';
        title.append(svgIcon('storage'));
        el('strong', device.model || `/dev/${device.name}`, title);
        if (device.model) el('span', `/dev/${device.name}`, title).className = 'device-path';
        el('span', isPart ? t('Partition') : t('Disk'), head).className = 'kind-tag';
        facts(row, [[t('Capacity'), bytes(device.size)], [t('Mount'), device.mount || '—'], [t('Filesystem'), device.fstype || '—']]);
        if (typeof device.percent === 'number' && Number.isFinite(device.percent)) {
          const level = device.percent >= 90 ? 'error' : device.percent >= 75 ? 'warning' : 'information';
          usageBar(row, device.percent, level, `${t('Storage usage')} · ${t('used')}`);
        }
        if (device.kind === 'disk') {
          const result = el('p', '', row); result.className = 'local-result'; result.setAttribute('role', 'status');
          const actions = el('div', null, row); actions.className = 'app-actions';
          actionButton(actions, t('Start SMART short test'), async () => {
            result.textContent = t('Requesting test…');
            try {
              await api('/api/v1/recovery/disk-test', { name: device.name, test: 'short' });
              result.textContent = t('Test started. A completed result is not yet available.');
            } catch (error) {
              result.textContent = errorText(error);
              throw error;
            }
          }, { iconName: 'activity', small: true });
        }
      });
    }
    const fsck = group(node, t('Filesystem check'), t('Checks unmounted filesystems without modifying them. Mounted filesystems are reported as mounted and need a maintenance reboot.'));
    const fsckActions = el('div', null, fsck); fsckActions.className = 'app-actions';
    const fsckResult = el('div', null, fsck); fsckResult.className = 'local-result fsck-result'; fsckResult.setAttribute('role', 'status');
    actionButton(fsckActions, t('Run check'), async () => {
      fsckResult.textContent = t('Checking…');
      let result;
      try {
        result = await api('/api/v1/recovery/host', { action: 'fsck' });
      } catch (error) {
        fsckResult.textContent = errorText(error);
        throw error;
      }
      fsckResult.replaceChildren();
      if (!(result.report || []).length) fsckResult.textContent = t('No disks found.');
      else renderFsckReport(fsckResult, result.report);
    }, { iconName: 'shield', small: true });
    actionButton(fsckActions, t('Repair filesystem…'), async () => {
      const ok = await confirmAction(
        t('Repair filesystems?'),
        t('Repairs unmounted filesystems in place. Mounted filesystems are skipped and need a maintenance reboot. Data loss is possible on damaged filesystems.'),
        { confirmLabel: t('Repair'), tone: 'danger' }
      );
      if (!ok) { notify(t('Cancelled.'), 'info'); return; }
      fsckResult.textContent = t('Repair started…');
      let result;
      try {
        result = await api('/api/v1/recovery/host', { action: 'fsck-repair' });
      } catch (error) {
        fsckResult.textContent = errorText(error);
        throw error;
      }
      if (!result || !result.accepted) throw new Error(t('Operation was not accepted.'));
      notify(t('Filesystem repair started. This can take a while.'), 'info');
      void pollFsckRepair(fsckResult);
    }, { iconName: 'wrench', variant: 'danger', small: true });
  }
  function renderFsckReport(container, report) {
    const labels = { mounted: t('Mounted – needs maintenance'), unavailable: t('Unavailable') };
    report.forEach(entry => {
      const row = el('div', null, container); row.className = 'check-row';
      const left = el('div', null, row);
      el('strong', entry.device, left);
      if (entry.detail) el('small', String(entry.detail).split('\n')[0], left);
      if (entry.state !== 'checked') {
        statusBadge(row, 'warning');
        if (labels[entry.state]) left.querySelector('strong').append(` · ${labels[entry.state]}`);
      } else {
        statusBadge(row, entry.ok ? 'information' : 'error');
      }
    });
  }
  async function pollFsckRepair(container) {
    const deadline = Date.now() + 10 * 60 * 1000;
    await new Promise(resolve => setTimeout(resolve, 2500));
    while (Date.now() < deadline) {
      let status;
      try {
        status = await api('/api/v1/recovery/host');
      } catch (error) {
        container.textContent = errorText(error);
        return;
      }
      const job = status && status.job;
      if (job && job.action === 'fsck-repair' && job.state !== 'running') {
        container.replaceChildren();
        if (job.state === 'complete' && Array.isArray(job.report)) {
          if (!job.report.length) container.textContent = t('No disks found.');
          else renderFsckReport(container, job.report);
          notify(t('Filesystem repair completed.'), 'success');
        } else {
          container.textContent = t('Filesystem repair failed.');
          notify(t('Filesystem repair failed.'), 'error', { sticky: true });
        }
        return;
      }
      await new Promise(resolve => setTimeout(resolve, 2000));
    }
    container.textContent = t('Filesystem repair is still running. Refresh this page to check the result.');
  }

  async function network() {
    const data = await api('/api/v1/recovery/network');
    const node = host('network-host');
    const overview = group(node, t('Connectivity'));
    facts(overview, [
      [t('Hostname'), data.hostname || '—'],
      [t('Gateway'), data.gateway || '—'],
      [t('DNS servers'), data.dns && data.dns.length ? data.dns.join(', ') : t('Managed by system')]
    ]);
    const networkActions = el('div', null, overview); networkActions.className = 'app-group__foot';
    actionButton(networkActions, t('Restart network services'), serviceRestartAction('network', t('Restart network services?'), t('Network connections are briefly interrupted. The device may be reachable again afterwards.'), t('Restart network services')), { iconName: 'restart', small: true });
    const list = group(node, t('Interfaces'), null, { meta: data.interfaces.length ? String(data.interfaces.length) : null });
    if (!data.interfaces.length) {
      emptyState(list, t('No network interfaces found.'), 'info');
    } else {
      data.interfaces.forEach(iface => {
        const row = el('div', null, list); row.className = 'service-row service-row--plain';
        const left = el('div', null, row); left.className = 'service-row__main';
        el('span', iface.name, left).className = 'row__title';
        el('span', iface.addresses.length ? iface.addresses.join(', ') : (iface.mac || '—'), left).className = 'service-row__meta';
        const state = String(iface.state || '').toLowerCase();
        statusBadge(row, state === 'up' ? 'running' : state === 'down' ? 'stopped' : 'warning');
      });
    }
    const test = group(node, t('Connectivity test'), t('Opens brief TCP connections to the gateway, name resolution and the internet.'));
    const testActions = el('div', null, test); testActions.className = 'app-actions';
    const results = el('div', null, test); results.className = 'local-result'; results.setAttribute('role', 'status');
    actionButton(testActions, t('Test connectivity'), async () => {
      results.textContent = t('Testing…');
      let data;
      try {
        data = await api('/api/v1/recovery/network-test', {});
      } catch (error) {
        results.textContent = errorText(error);
        throw error;
      }
      results.replaceChildren();
      const labels = { gateway: t('Gateway'), 'dns-server': t('DNS server'), resolver: t('Name resolution'), internet: t('Internet') };
      data.checks.forEach(check => {
        const row = el('div', null, results); row.className = 'check-row';
        const left = el('div', null, row);
        el('strong', labels[check.id] || check.id, left);
        if (check.target) el('small', check.target, left);
        statusBadge(row, check.ok ? 'running' : 'error', check.ok ? t('Reachable') : t('Unreachable'));
      });
      if (!data.checks.length) results.textContent = t('No checks possible.');
    }, { iconName: 'network', small: true });
  }

  function skeletonRows(parent, count = 5) {
    const wrap = el('div', null, parent); wrap.className = 'skeleton';
    for (let index = 0; index < count; index += 1) {
      const row = el('div', null, wrap); row.className = 'skeleton__row';
      const dot = el('span', null, row); dot.className = 'skeleton__dot';
      const copy = el('div', null, row);
      el('span', null, copy).className = 'skeleton__line';
      if (index % 2 === 0) el('span', null, copy).className = 'skeleton__line skeleton__line--short';
    }
    return wrap;
  }

  async function logs() {
    const node = host('logs-host');
    const controls = el('div', null, node); controls.className = 'filter-bar';
    const sourceField = el('label', null, controls); sourceField.className = 'field';
    el('span', t('Log source'), sourceField);
    const source = el('select', null, sourceField); source.setAttribute('aria-label', t('Log source'));
    [['platform', t('Platform')], ['system', t('System')]].forEach(([value, label]) => { const option = el('option', label, source); option.value = value; });
    const levelField = el('label', null, controls); levelField.className = 'field';
    el('span', t('Level'), levelField);
    const level = el('select', null, levelField); level.setAttribute('aria-label', t('Level'));
    [['', t('All levels')], ['warning', t('Warnings + errors')], ['error', t('Errors only')]].forEach(([value, label]) => { const option = el('option', label, level); option.value = value; });
    const listing = el('div', null, node); listing.className = 'log-view';
    const pager = el('div', null, node); pager.className = 'pager';
    async function load(offset) {
      const query = new URLSearchParams({ source: source.value, limit: '150', offset: String(Math.max(0, offset)) });
      if (level.value) query.set('level', level.value);
      source.disabled = level.disabled = true;
      listing.replaceChildren(); skeletonRows(listing, 6); pager.replaceChildren();
      try {
        const data = await api(`/api/v1/recovery/logs?${query}`);
        listing.replaceChildren();
        if (!data.available) callout(listing, 'error', t('Logs are unavailable on this device or access was denied.'));
        else if (!data.entries.length) emptyState(listing, t('No matching entries.'), 'info');
        else data.entries.forEach(entry => {
          const line = el('div', null, listing); line.className = 'log-line';
          const time = el('time', entry.at || '—', line);
          if (entry.at && !Number.isNaN(Date.parse(entry.at))) time.dateTime = entry.at;
          el('span', entry.message, line).className = 'log-message';
        });
        if (offset > 0) plainButton(pager, t('Newer'), () => load(Math.max(0, offset - 150)), { iconName: 'chevronLeft', small: true });
        if (data.available && data.entries.length === 150) plainButton(pager, t('Older'), () => load(offset + 150), { iconName: 'chevronRight', small: true });
      } catch (error) {
        listing.replaceChildren();
        callout(listing, 'error', errorText(error));
        throw error;
      } finally {
        source.disabled = level.disabled = false;
      }
    }
    const reload = () => load(0).catch(error => notify(errorText(error), 'error', { sticky: true }));
    source.addEventListener('change', reload);
    level.addEventListener('change', reload);
    await load(0);
  }

  async function boot() {
    const data = await api('/api/v1/recovery/boot');
    const node = host('boot-host');
    const overview = group(node, t('Boot'));
    facts(overview, [[t('Kernel'), data.kernel || '—'], [t('Uptime'), formatUptime(data.uptime)]]);
    const failed = group(node, t('Failed services'), null, { meta: data.failedUnits.length ? String(data.failedUnits.length) : null });
    if (!data.failedUnits.length) emptyState(failed, t('No failed services.'), 'check');
    else data.failedUnits.forEach(unit => {
      const row = el('div', null, failed); row.className = 'service-row service-row--plain';
      const left = el('div', null, row); left.className = 'service-row__main';
      el('span', unit.unit, left).className = 'row__title';
      statusBadge(row, 'error', t('Failed'));
    });
    const errors = group(node, t('Errors this boot'), null, { meta: data.errors.length ? String(data.errors.length) : null });
    if (!data.errors.length) {
      emptyState(errors, t('No error logs available, or no errors.'), 'check');
    } else {
      const view = el('div', null, errors); view.className = 'log-view';
      data.errors.forEach(message => {
        const line = el('div', null, view); line.className = 'log-line log-line--plain';
        el('span', message, line).className = 'log-message';
      });
    }
  }

  async function activity() {
    const node = host('activity-host');
    const filterRow = el('div', null, node); filterRow.className = 'filter-bar';
    const field = el('div', null, filterRow); field.className = 'field';
    el('span', t('Outcome'), field);
    const segmented = el('div', null, field); segmented.className = 'segmented';
    segmented.setAttribute('role', 'group'); segmented.setAttribute('aria-label', t('Outcome'));
    let outcome = '';
    const options = [['', t('All')], ['success', t('Success')], ['failure', t('Failure')], ['denied', t('Denied')]];
    const listing = el('div', null, node);
    const pager = el('div', null, node); pager.className = 'pager';
    const outcomeLabels = { success: t('Success'), failure: t('Failure'), denied: t('Denied') };
    const buttons = options.map(([value, label]) => {
      const button = el('button', label, segmented); button.type = 'button';
      button.setAttribute('aria-pressed', String(value === outcome));
      button.addEventListener('click', () => {
        if (outcome === value) return;
        outcome = value;
        buttons.forEach(item => item.setAttribute('aria-pressed', String(item.dataset.value === outcome)));
        load(0).catch(error => notify(errorText(error), 'error', { sticky: true }));
      });
      button.dataset.value = value;
      return button;
    });
    async function load(offset) {
      const query = new URLSearchParams({ limit: '50', offset: String(Math.max(0, offset)) });
      if (outcome) query.set('outcome', outcome);
      buttons.forEach(button => { button.disabled = true; });
      listing.replaceChildren(); skeletonRows(listing, 5); pager.replaceChildren();
      try {
        const data = await api(`/api/v1/recovery/audit?${query}`);
        listing.replaceChildren();
        if (!data.events.length) {
          emptyState(listing, t('No matching events.'), 'info');
        } else {
          const wrap = el('div', null, listing); wrap.className = 'table-wrap';
          const table = el('table', null, wrap);
          const thead = el('thead', null, table); const headerRow = el('tr', null, thead);
          [t('Time'), t('Action'), t('Outcome'), t('Source / target')].forEach(title => { const th = el('th', title, headerRow); th.scope = 'col'; });
          const body = el('tbody', null, table);
          data.events.forEach(event => {
            const row = el('tr', null, body);
            const timeCell = el('td', new Date(event.at * 1000).toLocaleString(), row); timeCell.dataset.label = t('Time');
            const actionCell = el('td', event.action, row); actionCell.dataset.label = t('Action');
            const outcomeCell = el('td', null, row); outcomeCell.dataset.label = t('Outcome');
            const outcomeState = event.outcome === 'success' ? 'information' : event.outcome === 'denied' ? 'warning' : event.outcome === 'failure' ? 'error' : 'disabled';
            statusBadge(outcomeCell, outcomeState, outcomeLabels[event.outcome] || event.outcome);
            const sourceCell = el('td', null, row); sourceCell.dataset.label = t('Source / target');
            sourceCell.title = event.actor || '';
            el('span', formatActor(event.actor), sourceCell);
            el('small', event.target || '—', sourceCell).className = 'event-target';
          });
        }
        if (offset > 0) plainButton(pager, t('Newer'), () => load(Math.max(0, offset - 50)), { iconName: 'chevronLeft', small: true });
        if (data.nextOffset != null) plainButton(pager, t('Older'), () => load(data.nextOffset), { iconName: 'chevronRight', small: true });
      } catch (error) {
        listing.replaceChildren();
        callout(listing, 'error', errorText(error));
        throw error;
      } finally {
        buttons.forEach(button => { button.disabled = false; });
      }
    }
    await load(0);
  }

  function formatActor(actor) {
    if (!actor) return '—';
    if (actor === 'os') return t('System');
    if (actor.startsWith('user:')) {
      const id = actor.slice(5);
      return `${t('User')} ${id.length > 12 ? `${id.slice(0, 8)}…` : id}`;
    }
    if (actor.startsWith('app:')) return `${t('App')} ${actor.slice(4)}`;
    return actor;
  }

  const JOB_ACTION_LABELS = () => ({
    backup: t('Backup'), restore: t('Restore'), fsck: t('Filesystem check'), 'fsck-repair': t('Filesystem repair'),
    'restart-service': t('Service restart'), 'restart-services': t('Restart services'),
    reboot: t('Restart device'), reset: t('Factory reset'), reinstall: t('Reinstall'),
    rollback: t('Restore backup'), poweroff: t('Power off')
  });
  async function fetchHostState() {
    try {
      return { status: await api('/api/v1/recovery/host') };
    } catch (error) {
      const message = error && error.status === 503
        ? t('The host maintenance service is not available. On the development server, host maintenance requires a rumahl OS image.')
        : t('Host maintenance is unavailable or not authorized. A maintenance operator must be configured on this device.');
      return { error: message, status: null };
    }
  }
  async function maintenance(parent, request, title, description, options = {}) {
    if (!await confirmAction(title, description, options)) { notify(t('Cancelled.'), 'info'); return; }
    // Mirror what the server will signal (server authoritatively also sends a
    // lifecycle event): a restart or a power-off, never guessed from timeouts.
    if (['reboot', 'restore', 'reset', 'reinstall', 'rollback', 'poweroff'].includes(request.action)) {
      const state = request.action === 'poweroff' ? 'shutting-down' : 'restarting';
      try { localStorage.setItem('rumahl.lifecycle', JSON.stringify({ state, at: Date.now() })); } catch (error) { /* ignore */ }
    }
    const result = await api('/api/v1/recovery/host', request);
    if (!result || !result.accepted) throw new Error(t('Operation was not accepted.'));
    if (['reboot', 'restore', 'reset', 'reinstall', 'rollback', 'poweroff'].includes(request.action)) {
      location.assign(`/recovery?reason=${request.action === 'poweroff' ? 'poweroff' : 'restart'}`);
      return;
    }
    const message = t('Operation accepted. The connection will be interrupted during maintenance. Reopen RRE when the device returns and check the operation status.');
    el('p', message, parent).className = 'local-result';
    notify(message, 'info', { sticky: true });
    const scope = parent.closest('.page') || parent;
    scope.dataset.maintenancePending = 'true';
    scope.querySelectorAll('button, select, input').forEach(control => {
      if (!control.classList.contains('toolbar-refresh')) control.disabled = true;
    });
  }
  function jobActionLabel(action) {
    const labels = JOB_ACTION_LABELS();
    return labels[action] || action;
  }

  async function backups() {
    const node = host('backups-host');
    const hostResult = await fetchHostState();
    if (!hostResult.status) {
      callout(node, 'error', hostResult.error, { title: t('Host maintenance') });
      return;
    }
    const status = hostResult.status;
    if (status.restorePending) callout(node, 'error', t('A restore was interrupted. The device remains locked for manual maintenance.'));
    if (status.job) {
      const labels = { running: t('Running'), complete: t('Complete'), failed: t('Failed') };
      callout(node, 'info', `${t('Last operation')}: ${jobActionLabel(status.job.action)} · ${labels[status.job.state] || status.job.state}`);
    }
    const create = group(node, t('Complete state backup'), t('Accounts, personal data, apps and container state. The device is temporarily unavailable while backing up.'));
    if (!status.backupAvailable) {
      callout(create, 'error', t('Required data volumes are not all available. Complete backups are currently disabled on this device.'));
    } else if (status.busy || status.restorePending) {
      callout(create, 'warning', t('Maintenance is currently unavailable or the device is busy.'));
    } else {
      const actions = el('div', null, create); actions.className = 'app-actions';
      actionButton(actions, t('Create backup'), () => maintenance(create, { action: 'backup' }, t('Create backup?'), t('All system services and containers will stop for a consistent snapshot and restart afterwards. Save unsaved work first.'), { confirmLabel: t('Create backup'), tone: 'warning' }), { iconName: 'backups', variant: 'primary' });
    }
    const list = group(node, t('Saved backups'), t('Stored locally on this device. Restore requires the same device, configuration and system build.'), { meta: status.backups.length ? String(status.backups.length) : null });
    if (!status.backups.length) {
      emptyState(list, t('No complete backups yet.'), 'info');
    } else {
      status.backups.forEach(backup => {
        const row = el('div', null, list); row.className = 'app-row';
        const head = el('div', null, row); head.className = 'app-row__head';
        el('strong', new Date(backup.at * 1000).toLocaleString(), head).className = 'app-row__title';
        statusBadge(head, backup.compatible ? 'information' : 'warning', backup.compatible ? t('Compatible') : t('Incompatible'));
        el('p', backup.id, row).className = 'app-row__meta mono-id';
        el('p', backup.compatible ? t('Matches this device and system build') : t('Incompatible with this device or system build'), row).className = 'app-row__meta';
        if (status.backupAvailable && backup.compatible && !status.busy && !status.restorePending) {
          const actions = el('div', null, row); actions.className = 'app-actions';
          actionButton(actions, t('Restore…'), () => maintenance(row, { action: 'restore', backupId: backup.id }, t('Restore this state?'), t('The current state will be replaced after creating an additional backup. Newer data and app changes will only be available in that backup. The device reboots in safe mode and all previous login sessions are invalidated.'), { confirmLabel: t('Restore'), tone: 'warning' }), { iconName: 'restart', small: true });
        }
      });
    }
    const scheduleGroup = group(node, t('Automatic backups'), t('Creates a complete backup at a fixed interval. The device is briefly unavailable while backing up.'));
    let current = status.schedule || { enabled: false, intervalHours: 24, keep: 3 };
    const summaryRow = el('div', null, scheduleGroup); summaryRow.className = 'service-row service-row--plain';
    const summaryMain = el('div', null, summaryRow); summaryMain.className = 'service-row__main';
    el('span', t('Current schedule'), summaryMain).className = 'row__title';
    const summary = el('span', scheduleSummary(current), summaryMain); summary.className = 'service-row__meta';
    const summaryBadge = statusBadge(summaryRow, current.enabled ? 'information' : 'disabled', current.enabled ? t('Active') : t('Inactive'));
    const form = el('div', null, scheduleGroup); form.className = 'schedule-form';
    const intervalField = el('label', null, form); intervalField.className = 'field';
    el('span', t('Interval'), intervalField);
    const interval = el('select', null, intervalField); interval.setAttribute('aria-label', t('Interval'));
    [[6, '6 h'], [12, '12 h'], [24, '24 h'], [168, t('Week')]].forEach(([value, label]) => { const option = el('option', label, interval); option.value = String(value); });
    interval.value = String(current.intervalHours);
    const keepField = el('label', null, form); keepField.className = 'field';
    el('span', t('Retention'), keepField);
    const keep = el('select', null, keepField); keep.setAttribute('aria-label', t('Retention'));
    [1, 2, 3, 5, 10].forEach(value => { const option = el('option', `${t('keep')} ${value}`, keep); option.value = String(value); });
    keep.value = String(current.keep);
    const actionRow = el('div', null, form); actionRow.className = 'schedule-form__actions';
    async function saveSchedule(enabled) {
      const result = await api('/api/v1/recovery/host', { action: 'schedule', enabled, intervalHours: Number(interval.value), keep: Number(keep.value) });
      current = result.schedule || { enabled, intervalHours: Number(interval.value), keep: Number(keep.value) };
      summary.textContent = scheduleSummary(current);
      setBadge(summaryBadge, current.enabled ? 'information' : 'disabled', current.enabled ? t('Active') : t('Inactive'));
      notify(t('Schedule saved.'), 'success');
      renderScheduleButtons();
    }
    function renderScheduleButtons() {
      actionRow.replaceChildren();
      actionButton(actionRow, current.enabled ? t('Save schedule') : t('Enable'), () => saveSchedule(true), { iconName: 'check', variant: 'primary', small: true });
      if (current.enabled) {
        actionButton(actionRow, t('Disable'), () => saveSchedule(false), { iconName: 'stop', small: true });
      }
    }
    renderScheduleButtons();
  }
  function scheduleSummary(value) {
    return value.enabled ? `${t('Active')} · ${t('every')} ${value.intervalHours} h · ${t('keep')} ${value.keep}` : t('Inactive');
  }

  async function system() {
    const node = host('system-host');
    const results = await Promise.allSettled([
      api('/api/v1/recovery/system'), api('/api/v1/recovery/settings'), fetchHostState()
    ]);
    if (results[0].status !== 'fulfilled') throw results[0].reason;
    const info = results[0].value;
    const release = info.osRelease || {};
    const overview = group(node, t('System'));
    facts(overview, [
      [t('System'), release.PRETTY_NAME || release.NAME || 'rumahl OS'],
      [t('Version'), release.VERSION || release.BUILD_ID || '—'],
      [t('Build'), info.build || t('unknown')],
      [t('Kernel'), info.kernel || '—'],
      [t('Hostname'), info.hostname || '—'],
      [t('Recovery mode'), accessInfo.bootRecovery ? t('Boot Recovery Environment (root)') : t('Live Recovery Environment')]
    ]);

    const behaviour = group(node, t('Recovery behaviour'), t('Controls how rumahl reacts to app crashes and blocked starts.'), { id: 'recovery-settings' });
    if (results[1].status !== 'fulfilled') {
      callout(behaviour, 'error', errorText(results[1].reason));
    } else {
      let settings = results[1].value;
      const modeRow = el('div', null, behaviour); modeRow.className = 'service-row service-row--plain';
      const modeMain = el('div', null, modeRow); modeMain.className = 'service-row__main';
      el('span', t('Current mode'), modeMain).className = 'row__title';
      el('span', settings.safeMode ? t('Safe mode is active: new app starts are blocked.') : t('Normal operation mode.'), modeMain).className = 'service-row__meta';
      statusBadge(modeRow, settings.safeMode ? 'warning' : 'information', settings.safeMode ? t('Safe mode') : t('Normal'));
      const row = el('div', null, behaviour); row.className = 'setting-row';
      const copy = el('div', null, row); copy.className = 'setting-row__copy';
      const title = el('strong', t('Automatically repair app crashes'), copy); title.id = 'setting-autoRepair';
      const description = el('p', t('Attempts to restart crashed apps using your permissions.'), copy); description.id = 'setting-description-autoRepair';
      const localResult = el('p', '', copy); localResult.className = 'local-result'; localResult.setAttribute('role', 'status');
      const controls = el('div', null, row); controls.className = 'setting-row__control';
      const control = el('button', null, controls); control.type = 'button'; control.className = 'switch';
      control.setAttribute('role', 'switch'); control.setAttribute('aria-labelledby', title.id); control.setAttribute('aria-describedby', description.id);
      const thumb = el('span', null, control); thumb.className = 'switch__thumb';
      function renderSwitch() {
        control.setAttribute('aria-checked', String(settings.autoRepair));
      }
      control.addEventListener('click', async () => {
        control.disabled = true; localResult.textContent = '';
        try {
          const next = { ...settings, autoRepair: !settings.autoRepair };
          await api('/api/v1/recovery/settings', { autoRepair: next.autoRepair }, 'PUT');
          settings = next; renderSwitch(); localResult.textContent = t('Saved.');
          notify(t('Saved.'), 'success');
        } catch (error) {
          localResult.textContent = errorText(error);
          notify(errorText(error), 'error', { sticky: true });
        } finally {
          control.disabled = false;
        }
      });
      renderSwitch();
    }
    const access = group(node, t('Recovery access'), t('This browser holds a recovery session unlocked with the recovery password.'));
    const accessActions = el('div', null, access); accessActions.className = 'app-actions';
    actionButton(accessActions, t('Lock recovery session'), async () => {
      await api('/api/v1/recovery/lock', {});
      location.reload();
    }, { iconName: 'lock', small: true });

    const hostResult = results[2].status === 'fulfilled' ? results[2].value : { error: t('Host maintenance is unavailable or not authorized. A maintenance operator must be configured on this device.'), status: null };
    if (!hostResult.status) {
      callout(node, 'error', hostResult.error, { title: t('Host maintenance') });
      return;
    }
    const status = hostResult.status;
    if (status.restorePending) {
      callout(node, 'error', t('A restore was interrupted. The device remains locked for manual maintenance.'));
      return;
    }
    if (status.busy) {
      callout(node, 'warning', t('Maintenance is currently unavailable or the device is busy.'));
      return;
    }
    const restartGroup = group(node, t('Restart device'), t('Ends all running sessions and reboots the entire device.'));
    const restartActions = el('div', null, restartGroup); restartActions.className = 'app-actions';
    actionButton(restartActions, t('Restart normally'), () => maintenance(restartGroup, { action: 'reboot', safeMode: false }, t('Restart device?'), t('All apps will stop. Unsaved work will be lost. rumahl will boot in normal mode.'), { confirmLabel: t('Restart'), tone: 'warning' }), { iconName: 'restart' });
    actionButton(restartActions, t('Restart in safe mode'), () => maintenance(restartGroup, { action: 'reboot', safeMode: true }, t('Restart in safe mode?'), t('All apps will stop. The next boot leaves the app supervisor and container engine disabled. Safe mode remains active until a normal restart.'), { confirmLabel: t('Restart in safe mode'), tone: 'warning' }), { iconName: 'shield' });
    const maintenanceGroup = group(node, t('Maintenance'), t('System changes require host permission and restart the device.'));
    const maintenanceActions = el('div', null, maintenanceGroup); maintenanceActions.className = 'app-actions';
    actionButton(maintenanceActions, t('Restore newest backup'), () => maintenance(maintenanceGroup, { action: 'rollback' }, t('Restore newest backup?'), t('The newest compatible backup replaces the current state and the device reboots in safe mode. The OS image itself is not changed.'), { confirmLabel: t('Restore'), tone: 'warning' }), { iconName: 'backups' });
    const reset = group(node, t('Factory reset / reinstall'), t('Erases accounts, personal data and installed apps. Not reversible.'));
    const resetActions = el('div', null, reset); resetActions.className = 'app-actions';
    actionButton(resetActions, t('Factory reset…'), () => maintenance(reset, { action: 'reset' }, t('Perform factory reset?'), t('All accounts, personal data and apps are erased and the device reboots. This cannot be undone.'), { confirmLabel: t('Factory reset'), tone: 'danger' }), { iconName: 'alert', variant: 'danger' });
    actionButton(resetActions, t('Reinstall…'), () => maintenance(reset, { action: 'reinstall' }, t('Reinstall the system?'), t('All data is erased and the device returns to its factory state. This cannot be undone.'), { confirmLabel: t('Reinstall'), tone: 'danger' }), { iconName: 'alert', variant: 'danger' });
    const power = group(node, t('Power off'), t('Safely powers the entire device off. It must be switched back on to continue.'));
    const powerActions = el('div', null, power); powerActions.className = 'app-actions';
    actionButton(powerActions, t('Power off device'), () => maintenance(power, { action: 'poweroff' }, t('Power off the device?'), t('All running sessions and apps will stop. The device must then be switched on again manually.'), { confirmLabel: t('Power off'), tone: 'danger' }), { iconName: 'power', variant: 'danger' });
  }

  function scrollToRecoverySettings() {
    const target = document.getElementById('recovery-settings');
    if (target) target.scrollIntoView({ block: 'start', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  }
  function refreshOpenWindows() {
    [...windows.values()].filter(entry => !entry.frame.hidden).forEach(entry => loadWindow(entry.name));
  }
  function setAuthSubmitLabel(label) {
    if (!authSubmit) return;
    const target = authSubmit.querySelector('.btn-label');
    if (target) target.textContent = label;
  }
  function clearLockout() {
    if (lockoutTimer) clearInterval(lockoutTimer);
    lockoutTimer = null; lockoutUntil = 0;
  }
  function startLockout(seconds) {
    clearLockout();
    lockoutUntil = Date.now() + Math.max(1, seconds) * 1000;
    if (authInput) authInput.disabled = false;
    if (authSubmit) authSubmit.disabled = true;
    setAuthSubmitLabel(t('Unlock'));
    const tick = () => {
      const remaining = Math.max(0, Math.ceil((lockoutUntil - Date.now()) / 1000));
      if (remaining <= 0) {
        clearLockout();
        if (authSubmit) authSubmit.disabled = false;
        if (authError) authError.textContent = '';
        if (authInput) authInput.focus();
        return;
      }
      if (authError) authError.textContent = t('Too many attempts. Try again in {seconds} seconds.').replace('{seconds}', String(remaining));
    };
    tick();
    lockoutTimer = setInterval(tick, 1000);
  }
  function showAuthGate(options = {}) {
    clearLockout();
    document.body.classList.remove('auth-pending', 'is-authenticated');
    if (healthTimer) { clearInterval(healthTimer); healthTimer = null; }
    if (!authGate) return;
    authGate.hidden = false;
    if (authInput) { authInput.value = ''; authInput.disabled = false; }
    if (authSubmit) authSubmit.disabled = false;
    setAuthSubmitLabel(t('Unlock'));
    if (authError) authError.textContent = '';
    if (options.configured === false) {
      if (authInput) authInput.disabled = true;
      if (authSubmit) authSubmit.disabled = true;
      if (authError) authError.textContent = t('Recovery password is not configured on this device. Run device setup or configure it from the host console.');
      return;
    }
    if (options.lockedSeconds > 0) {
      startLockout(options.lockedSeconds);
      return;
    }
    if (options.expired && authError) authError.textContent = t('Your recovery session expired. Enter the recovery password again.');
    if (authInput) window.setTimeout(() => { if (!authGate.hidden) authInput.focus(); }, 0);
  }
  function lockRecovery(expired = false) {
    showAuthGate({ configured: true, expired });
  }
  function rootTerminal() {
    const target = document.getElementById('terminal-host');
    if (!target) return Promise.resolve();
    if (!accessInfo.rootTerminal) throw new Error(t('The root terminal is only available in the boot Recovery Environment.'));
    if (terminalState) { try { terminalState.focus(); } catch (error) { /* ignore */ } return Promise.resolve(); }
    if (typeof window.Terminal !== 'function') throw new Error(t('The terminal component could not be loaded.'));
    target.replaceChildren();
    const surface = el('div', null, target);
    surface.style.width = '100%'; surface.style.height = '100%';
    const terminal = new window.Terminal({
      cursorBlink: true,
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
      fontSize: 13,
      theme: { background: '#0b1116', foreground: '#f5f7f6', cursor: '#5db78e', selectionBackground: '#28694c88' }
    });
    let fit = null;
    if (window.FitAddon && typeof window.FitAddon.FitAddon === 'function') {
      fit = new window.FitAddon.FitAddon();
      terminal.loadAddon(fit);
    }
    terminal.open(surface);
    const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const socket = new WebSocket(`${scheme}//${location.host}/api/v1/recovery/terminal/session`);
    socket.binaryType = 'arraybuffer';
    const encoder = new TextEncoder();
    function resize() {
      if (socket.readyState !== WebSocket.OPEN) return;
      try {
        if (fit) fit.fit();
        else {
          const rect = target.getBoundingClientRect();
          const cols = Math.max(40, Math.floor((rect.width - 24) / 8));
          const rows = Math.max(8, Math.floor((rect.height - 24) / 18));
          terminal.resize(cols, rows);
        }
        socket.send(JSON.stringify({ rows: terminal.rows, cols: terminal.cols }));
      } catch (error) { /* ignore resize races */ }
    }
    terminal.onData(data => { if (socket.readyState === WebSocket.OPEN) socket.send(encoder.encode(data)); });
    socket.onopen = () => { resize(); terminal.focus(); };
    socket.onmessage = event => {
      if (typeof event.data === 'string') terminal.write(event.data);
      else if (event.data instanceof ArrayBuffer) terminal.write(new Uint8Array(event.data));
      else if (event.data && typeof event.data.text === 'function') event.data.text().then(text => terminal.write(text)).catch(() => undefined);
    };
    socket.onclose = () => { try { terminal.write(`\r\n\r\n[${t('Connection closed')}]\r\n`); } catch (error) { /* ignore */ } };
    const onResize = () => resize();
    window.addEventListener('resize', onResize);
    const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(() => resize()) : null;
    if (observer) observer.observe(target);
    terminalState = {
      terminal,
      focus() { terminal.focus(); },
      dispose() {
        window.removeEventListener('resize', onResize);
        if (observer) observer.disconnect();
        try { socket.close(); } catch (error) { /* ignore */ }
        try { terminal.dispose(); } catch (error) { /* ignore */ }
        terminalState = null;
        target.replaceChildren();
      }
    };
    return Promise.resolve();
  }
  function applyMode(info) {
    if (!info || typeof info !== 'object') return;
    const boot = info.mode === 'boot' || info.bootRecovery === true;
    accessInfo = {
      mode: boot ? 'boot' : 'live',
      bootRecovery: boot,
      fullAccess: info.fullAccess === true || boot,
      rootTerminal: info.rootTerminal === true,
      emergency: info.emergency === true
    };
    const title = boot ? t('rumahl Recovery Environment') : t('Live rumahl Recovery Environment');
    document.title = title;
    const authTitle = document.getElementById('auth-title');
    if (authTitle) authTitle.textContent = title;
    const authHint = document.getElementById('auth-hint');
    if (authHint) {
      authHint.textContent = boot
        ? t('Boot Recovery Environment: full system access with root. Only available from the boot menu.')
        : t('Live Recovery Environment: always available while rumahl OS is running, with limited recovery access. Root and full system access require booting the Recovery Environment.');
    }
    const brand = document.getElementById('brand-home');
    if (brand) { brand.setAttribute('aria-label', title); brand.title = title; }
    const desktop = document.getElementById('rre-desktop');
    if (desktop) desktop.setAttribute('aria-label', title);
    const terminalEntry = windows.get('terminal');
    if (terminalEntry && terminalEntry.dock) terminalEntry.dock.hidden = !accessInfo.rootTerminal;
    if (terminalEntry && !accessInfo.rootTerminal && !terminalEntry.frame.hidden) hideWindow(terminalEntry, true);
    if (!accessInfo.rootTerminal && terminalState) terminalState.dispose();
  }
  function startRecovery() {
    clearLockout();
    document.body.classList.remove('auth-pending');
    document.body.classList.add('is-authenticated');
    if (authGate) authGate.hidden = true;
    if (!recoveryStarted) {
      recoveryStarted = true;
      openWindow('control');
    } else {
      const visible = [...windows.values()].filter(entry => !entry.frame.hidden);
      if (visible.length) refreshOpenWindows(); else openWindow('control');
    }
    if (!healthTimer) healthTimer = setInterval(pollHealth, 30000);
  }
  async function checkRecoveryAuth() {
    document.body.classList.add('auth-pending');
    document.body.classList.remove('is-authenticated');
    try {
      const response = await fetch('/api/v1/recovery/auth', { credentials: 'same-origin', cache: 'no-store' });
      let payload = null;
      try { payload = response.ok ? await response.json() : null; } catch (error) { payload = null; }
      if (payload) applyMode(payload);
      if (payload && payload.authenticated) {
        startRecovery();
        return;
      }
      if (payload) {
        showAuthGate({
          configured: payload.configured !== false,
          lockedSeconds: Number(payload.lockedSeconds) > 0 ? Number(payload.lockedSeconds) : 0,
        });
        return;
      }
      showAuthGate({});
      if (authSubmit) authSubmit.disabled = true;
      if (authError) authError.textContent = `${t('Request failed')} (${response.status})`;
    } catch (error) {
      showAuthGate({});
      if (authSubmit) authSubmit.disabled = true;
      if (authError) authError.textContent = t('Connection failed');
    }
  }
  if (authForm) {
    authForm.addEventListener('submit', async event => {
      event.preventDefault();
      if (!authInput || authInput.disabled || !authSubmit || authSubmit.disabled) return;
      const password = authInput.value;
      if (!password) {
        if (authError) authError.textContent = t('Enter the recovery password.');
        authInput.focus();
        return;
      }
      authInput.disabled = true;
      authSubmit.disabled = true;
      setAuthSubmitLabel(t('Checking…'));
      if (authError) authError.textContent = '';
      let failed = false;
      try {
        const response = await fetch('/api/v1/recovery/auth', {
          method: 'POST', credentials: 'same-origin', cache: 'no-store',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ password })
        });
        if (response.ok) {
          authInput.value = '';
          authInput.disabled = false;
          setAuthSubmitLabel(t('Unlock'));
          startRecovery();
          return;
        }
        let payload = {};
        try { payload = await response.json(); } catch (error) { payload = {}; }
        if (response.status === 401) {
          if (authError) authError.textContent = t('Incorrect recovery password.');
          failed = true;
        } else if (response.status === 429) {
          const retry = Number(payload.retryAfter || payload.retry_after || response.headers.get('retry-after') || 30);
          authInput.disabled = false;
          startLockout(retry);
          return;
        } else if (response.status === 503) {
          if (authError) authError.textContent = t('Recovery password is not configured on this device. Run device setup or configure it from the host console.');
          authInput.disabled = true;
          authSubmit.disabled = true;
          setAuthSubmitLabel(t('Unlock'));
          return;
        } else {
          if (authError) authError.textContent = `${t('Request failed')} (${response.status})`;
          failed = true;
        }
      } catch (error) {
        if (authError) authError.textContent = t('Connection failed');
        failed = true;
      }
      if (failed) {
        authInput.disabled = false;
        authSubmit.disabled = false;
        setAuthSubmitLabel(t('Unlock'));
        authInput.focus();
        authInput.select();
      }
    });
  }

  // Auto-redirect handover: a calm, self-diagnosing screen. A restart or
  // power-off appears only when the server signalled it (a WebSocket lifecycle
  // event, remembered in localStorage). Otherwise the screen tells "this device
  // is offline" apart from "rumahl OS is unreachable" and waits patiently.
  function handover(params) {
    const forced = params.get('state');
    const reason = params.get('reason');
    const detail = params.get('detail');
    // Boot and renderer crashes are client-side failures: automatically
    // returning to the same shell would create a redirect loop. Keep the user
    // on this screen and let "Try again" perform an explicit handover.
    const autoReturn = reason !== 'boot' && reason !== 'crash';
    let lifecycleState = null;
    try {
      const stored = JSON.parse(localStorage.getItem('rumahl.lifecycle') || 'null');
      if (stored && Date.now() - stored.at < 600000) lifecycleState = stored.state;
    } catch (error) { /* ignore */ }
    if (reason === 'poweroff') lifecycleState = 'shutting-down';
    else if (reason === 'restart' || reason === 'reboot') lifecycleState = 'restarting';
    const path = 'M 9.47163 471.21342 Q 0 471.21342 0 461.74179 V 203.63996 C 0 80.50881 80.50883 0 201.27207 0 H 241.52649 Q 250.99811 0 250.99811 9.47163 V 94.71626 Q 250.99811 104.18789 241.52649 104.18789 H 210.74370 C 144.44231 104.18789 101.81999 144.44230 101.81999 210.74369 V 461.74179 Q 101.81999 471.21342 92.34836 471.21342 Z';
    const style = el('style', null, document.head);
    style.textContent = '.hand{position:fixed;inset:0;z-index:2147483000;display:flex;flex-direction:column;align-items:center;overflow-x:hidden;overflow-y:auto;padding:32px 24px 48px;background:radial-gradient(circle at 50% 42%,#ffffff0b,transparent 29%),radial-gradient(circle at 50% 115%,#ffffff07,transparent 42%),#050505;color:#fff;font-family:Inter,ui-sans-serif,system-ui,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif}'
      + '.hand__brand{position:absolute;left:50%;top:50%;z-index:1;width:clamp(72px,8.2vw,116px);aspect-ratio:1;display:grid;place-items:center;color:#fff;transform:translate(-50%,-50%);will-change:transform;animation:hand-brand-rise 1.2s cubic-bezier(.16,1,.3,1) .45s both}'
      + '.hand__brand::before{content:"";position:absolute;inset:-58%;z-index:-1;border-radius:50%;background:radial-gradient(circle,#ffffff33 0%,#ffffff12 32%,#ffffff08 53%,transparent 70%);opacity:.2;animation:hand-brand-glow 3.4s ease-in-out infinite}'
      + '.hand__brand svg{display:block;width:100%;height:100%;filter:drop-shadow(0 0 44px #ffffff16)}'
      + '@keyframes hand-brand-rise{0%{opacity:0;transform:translate(-50%,calc(-50% + 10px)) scale(.93)}45%{opacity:1}100%{opacity:1;transform:translate(-50%,calc(-50dvh + clamp(32px,7vh,72px))) scale(.54)}}'
      + '@keyframes hand-brand-glow{0%,100%{opacity:.16;transform:scale(.9)}50%{opacity:.55;transform:scale(1.08)}}'
      + '.hand__center{position:relative;z-index:1;width:min(560px,100%);margin-top:clamp(150px,24vh,240px);display:grid;gap:14px;justify-items:center;text-align:center;opacity:0;animation:hand-content-in .65s .95s ease forwards}'
      + '@keyframes hand-content-in{to{opacity:1}}'
      + '.hand__status{display:flex;align-items:center;gap:9px;min-height:18px;color:#8f98a6;font-size:12px;font-weight:600;letter-spacing:.14em;text-transform:uppercase}'
      + '.hand__spinner{width:15px;height:15px;flex:none;border-radius:50%;border:1.5px solid #ffffff24;border-top-color:#fff;animation:handspin .8s linear infinite}'
      + '@keyframes handspin{to{transform:rotate(360deg)}}'
      + '.hand h1{margin:0;font-size:clamp(23px,2.4vw,29px);font-weight:600;letter-spacing:-.03em;line-height:1.2}'
      + '.hand p{margin:0;max-width:470px;color:#9aa2ae;font-size:14px;line-height:1.65}'
      + '.hand__detail{width:100%;max-width:520px;padding:12px 14px;border:1px solid #ffffff1a;border-radius:12px;background:#ffffff0a;text-align:left}'
      + '.hand__detail[hidden]{display:none}'
      + '.hand__detail span{display:block;margin-bottom:6px;color:#7f8997;font-size:12px;font-weight:600;letter-spacing:.12em;text-transform:uppercase}'
      + '.hand__detail code{display:block;max-height:150px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;color:#e7edf7;font:12px/1.55 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}'
      + '.hand__tips{list-style:none;margin:2px 0 0;padding:0;display:grid;gap:8px;width:100%;max-width:470px;text-align:left}'
      + '.hand__tips li{padding:9px 12px;border:1px solid #ffffff17;border-radius:10px;background:#ffffff08;color:#b8c1cc;font-size:12.5px}'
      + '.hand__tips[hidden]{display:none}'
      + '.hand__actions{display:flex;gap:10px;flex-wrap:wrap;justify-content:center;margin-top:4px}'
      + '.hand button{border:1px solid #ffffff26;background:#ffffff10;color:#fff;border-radius:10px;padding:9px 16px;font:inherit;cursor:pointer}'
      + '.hand button.primary{background:#fff;color:#000;border-color:#fff}'
      + '@media (prefers-reduced-motion:reduce){.hand__brand,.hand__brand::before,.hand__center{animation:none!important}.hand__brand{transform:translate(-50%,calc(-50dvh + clamp(32px,7vh,72px))) scale(.54)}.hand__center{opacity:1}}';
    const overlay = el('div', null, document.body); overlay.className = 'hand';
    overlay.setAttribute('role', 'status'); overlay.setAttribute('aria-live', 'polite');
    const detailText = detail && detail.trim() ? detail.trim().slice(0, 2000) : '';
    overlay.innerHTML = `<div class="hand__brand" aria-hidden="true"><svg viewBox="0 0 251 472" fill="currentColor"><path d="${path}"/></svg></div><div class="hand__center"><div class="hand__status"><span class="hand__spinner"></span><span class="hand__eyebrow">${reason ? 'rumahl OS · ' + escapeHtml(reason) : 'rumahl OS'}</span></div><h1></h1><p class="hand__description"></p><div class="hand__detail" hidden><span>Details</span><code></code></div><ul class="hand__tips" hidden></ul><div class="hand__actions"></div></div>`;
    const spinner = overlay.querySelector('.hand__spinner');
    const title = overlay.querySelector('h1');
    const description = overlay.querySelector('.hand__description');
    const detailBox = overlay.querySelector('.hand__detail');
    const detailCode = overlay.querySelector('.hand__detail code');
    const tips = overlay.querySelector('.hand__tips');
    const actionRow = overlay.querySelector('.hand__actions');
    if (detailText) {
      detailCode.textContent = detailText;
      detailBox.hidden = false;
    }
    const start = Date.now();
    const RETURN_MIN_MS = 3200;
    let online = navigator.onLine !== false;
    let checking = false;
    let healthyChecks = 0;
    let returnTimer;
    let connectivity = 'unknown';
    let last = '';
    // The worker can probe the network; the page cannot (its CSP is connect-src
    // 'self'). This separates "this device is offline" from "rumahl OS offline".
    function classifyConnectivity() {
      return new Promise(resolve => {
        if (!online) return resolve('device');
        if (!navigator.serviceWorker || !navigator.serviceWorker.controller) return resolve('unknown');
        const channel = new MessageChannel();
        const timer = setTimeout(() => resolve('unknown'), 4000);
        channel.port1.onmessage = event => { clearTimeout(timer); resolve((event.data && event.data.connectivity) || 'unknown'); };
        navigator.serviceWorker.controller.postMessage({ type: 'RUMAHL_CONNECTIVITY' }, [channel.port2]);
      });
    }
    function phase() {
      if (forced) return forced === 'offline' || forced === 'device' ? 'device' : forced === 'error' || forced === 'server' ? 'unreachable' : forced === 'reboot' || forced === 'restart' ? 'restarting' : forced;
      if (!online || connectivity === 'device') return 'device';
      if (lifecycleState === 'shutting-down') return 'shutting-down';
      if (lifecycleState === 'restarting') return 'restarting';
      const elapsed = Date.now() - start;
      if (elapsed < 15000) return 'connecting';
      if (elapsed < 60000) return 'slow';
      return 'unreachable';
    }
    function copy(state) {
      if (state === 'device') return [t('This device is offline'), t('There is no network connection. rumahl OS cannot be reached this way right now.')];
      if (state === 'connecting') return [t('Connecting…'), t('One moment while we connect you to rumahl OS.')];
      if (state === 'slow') return [t('This is taking a little longer…'), t('The system is not responding yet. We keep trying.')];
      if (state === 'shutting-down') return [t('rumahl OS is shutting down…'), t('Apps are closing safely and the device will power off in a moment.')];
      if (state === 'restarting') return [t('rumahl OS is restarting…'), t('Apps are closing safely and the device is starting again.')];
      if (state === 'poweroff') return [t('rumahl OS has shut down'), t('The device is powered off. Turn it back on to continue.')];
      return [t('rumahl OS is not reachable'), connectivity === 'server' ? t('Your connection seems fine, but the device itself is not responding.') : t('The device is not responding even after a longer time.')];
    }
    function tipsFor(state) {
      if (state === 'device') return [t("Check this device's Wi-Fi or the network cable."), t('Check that your router or switch is powered on.'), t('Test another device or a mobile connection.')];
      if (state === 'connecting' || state === 'slow') return [t('Please give it a moment.'), t('A restart can take up to a minute.')];
      if (state === 'shutting-down') return [t('A shutdown in progress can take up to a minute.'), t('Do not switch off the device while the indicator is still active.')];
      if (state === 'restarting') return [t('A restart in progress can take up to a minute.'), t('Do not cut power while the indicator is still active.')];
      if (state === 'poweroff') return [t('Turn the device back on.'), t('Check the power supply.')];
      return [t('Check that the rumahl device is powered on.'), t("Check the device's network connection (cable or Wi-Fi)."), t('Open the recovery tools to inspect the state.')];
    }
    function show(state) {
      if (state === last) return;
      last = state;
      const message = copy(state);
      title.textContent = message[0];
      description.textContent = message[1];
      spinner.hidden = state === 'device' || state === 'unreachable' || state === 'poweroff';
      tips.replaceChildren();
      const list = tipsFor(state);
      list.forEach(text => el('li', text, tips));
      tips.hidden = list.length === 0;
      actionRow.replaceChildren();
      const retry = el('button', t('Try again'), actionRow);
      retry.addEventListener('click', () => {
        last = '';
        retry.disabled = true;
        spinner.hidden = false;
        title.textContent = t('Checking system…');
        if (!autoReturn) {
          // A short verification window before an explicit handover avoids a
          // second recovery loop while the shell settles after a crash.
          window.setTimeout(() => location.assign('/'), 1200);
          return;
        }
        refreshConnectivity();
        probe();
      });
      if (state !== 'device' && state !== 'poweroff') {
        const tools = el('button', t('Open recovery tools'), actionRow);
        tools.className = 'primary';
        tools.addEventListener('click', () => overlay.remove());
      }
    }
    async function probe() {
      if (!autoReturn || checking || document.hidden || forced || lifecycleState === 'shutting-down') return;
      checking = true;
      try {
        const response = await fetch('/', { credentials: 'same-origin', cache: 'no-store' });
        const type = response.headers.get('content-type') || '';
        if (response.ok && type.includes('text/html')) {
          healthyChecks += 1;
          const elapsed = Date.now() - start;
          if (elapsed >= RETURN_MIN_MS && healthyChecks >= 2) {
            try { localStorage.removeItem('rumahl.lifecycle'); } catch (error) { /* ignore */ }
            location.assign('/');
            return;
          }
          clearTimeout(returnTimer);
          returnTimer = window.setTimeout(probe, Math.max(350, Math.min(1200, RETURN_MIN_MS - elapsed)));
        } else {
          healthyChecks = 0;
        }
      } catch (error) {
        healthyChecks = 0;
      } finally { checking = false; }
    }
    function refreshConnectivity() { classifyConnectivity().then(value => { connectivity = value; }); }
    function tick() { show(phase()); probe(); }
    window.addEventListener('online', () => { online = true; refreshConnectivity(); tick(); });
    window.addEventListener('offline', () => { online = false; connectivity = 'device'; tick(); });
    document.addEventListener('visibilitychange', () => { if (!document.hidden) { refreshConnectivity(); tick(); } });
    refreshConnectivity();
    tick();
    setInterval(tick, 5000);
    setInterval(refreshConnectivity, 10000);
  }
  function escapeHtml(value) {
    return String(value).replace(/[&<>"']/g, character => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[character]);
  }

  // Windows, focus and the dock.
  const HOST_IDS = {
    control: 'overview-host', diagnostics: 'recovery-detail', storage: 'disks-host', network: 'network-host',
    logs: 'logs-host', boot: 'boot-host', activity: 'activity-host', backups: 'backups-host', system: 'system-host',
    terminal: 'terminal-host'
  };
  const LOADERS = { control: diagnose, diagnostics: components, storage: disks, network: network, logs: logs, boot: boot, activity: activity, backups: backups, system: system, terminal: rootTerminal };
  const TOOL_META = [
    ['control', 'Overview', 'overview'],
    ['diagnostics', 'Apps', 'apps'],
    ['storage', 'Storage', 'storage'],
    ['network', 'Network', 'network'],
    ['logs', 'Logs', 'logs'],
    ['boot', 'Boot', 'boot'],
    ['activity', 'Activity', 'activity'],
    ['backups', 'Backups', 'backups'],
    ['system', 'System', 'system'],
    ['terminal', 'Terminal', 'terminal']
  ];
  const windows = new Map();
  let focusedEntry = null;
  const dock = document.getElementById('rre-dock');
  const emptyDesktop = document.getElementById('desktop-empty');
  let topLayer = 1;
  const MIN_WIDTH = 420;
  const MIN_HEIGHT = 320;

  function renderSkeletonFor(name) {
    const target = document.getElementById(HOST_IDS[name]);
    if (!target) return;
    if (name === 'terminal') {
      if (!terminalState) target.replaceChildren();
      return;
    }
    target.replaceChildren();
    const wrap = el('div', null, target); wrap.className = 'skeleton';
    if (name === 'control') {
      const hero = el('div', null, wrap); hero.className = 'skeleton__hero';
      el('span', null, hero).className = 'skeleton__icon';
      const copy = el('div', null, hero);
      el('span', null, copy).className = 'skeleton__line skeleton__line--title';
      el('span', null, copy).className = 'skeleton__line skeleton__line--short';
      const columns = el('div', null, wrap); columns.className = 'skeleton__columns';
      for (let column = 0; column < 2; column += 1) {
        const panel = el('div', null, columns); panel.className = 'skeleton__panel';
        for (let line = 0; line < 3; line += 1) {
          const row = el('span', null, panel);
          row.className = `skeleton__line${line === 0 ? ' skeleton__line--title' : line === 1 ? ' skeleton__line--short' : ''}`;
        }
      }
    } else {
      skeletonRows(wrap, 5);
    }
  }
  function renderPageError(name, error) {
    const target = document.getElementById(HOST_IDS[name]);
    if (!target) return;
    target.replaceChildren();
    callout(target, 'error', errorText(error), {
      title: t('Could not load this view'),
      action: body => { plainButton(body, t('Try again'), () => loadWindow(name), { iconName: 'refresh', small: true }); }
    });
  }
  function updateEmptyState() {
    const anyVisible = [...windows.values()].some(entry => !entry.frame.hidden);
    main.classList.toggle('has-window', anyVisible);
    if (emptyDesktop) emptyDesktop.setAttribute('aria-hidden', String(anyVisible));
  }
  function updateDockState() {
    windows.forEach(entry => {
      if (!entry.dock) return;
      const visible = !entry.frame.hidden;
      entry.dock.classList.toggle('is-open', entry.opened);
      entry.dock.classList.toggle('is-focused', entry === focusedEntry && visible);
      entry.dock.setAttribute('aria-expanded', String(visible));
    });
  }
  function fitWindow(entry) {
    if (!entry || entry.frame.hidden || entry.frame.classList.contains('is-maximized')) return;
    if (matchMedia('(max-width: 650px)').matches) return;
    const width = entry.frame.offsetWidth;
    const height = entry.frame.offsetHeight;
    const areaWidth = main.clientWidth;
    const areaHeight = main.clientHeight;
    const left = parseFloat(entry.frame.style.left) || 0;
    const top = parseFloat(entry.frame.style.top) || 0;
    entry.frame.style.left = `${Math.max(0, Math.min(left, Math.max(0, areaWidth - width)))}px`;
    entry.frame.style.top = `${Math.max(0, Math.min(top, Math.max(0, areaHeight - height)))}px`;
  }
  function positionInitial(entry) {
    if (entry.positionSet) return;
    const areaWidth = main.clientWidth;
    const areaHeight = main.clientHeight;
    const width = entry.frame.offsetWidth;
    const height = entry.frame.offsetHeight;
    const visibleOthers = [...windows.values()].filter(item => item !== entry && !item.frame.hidden).length;
    const shift = visibleOthers === 0 ? 0 : Math.min(visibleOthers, 5) * 28 - 56;
    const left = Math.max(0, (areaWidth - width) / 2 + shift);
    const top = Math.max(0, (areaHeight - height) / 2 + shift);
    entry.frame.style.left = `${left}px`;
    entry.frame.style.top = `${top}px`;
    entry.positionSet = true;
    fitWindow(entry);
  }
  function focusWindow(entry, moveFocus = true) {
    focusedEntry = entry;
    windows.forEach(item => item.frame.classList.toggle('is-focused', item === entry));
    entry.frame.style.zIndex = String(++topLayer);
    updateDockState();
    if (moveFocus) entry.bar.focus({ preventScroll: true });
  }
  function hideWindow(entry, close) {
    entry.frame.hidden = true;
    if (close) entry.opened = false;
    const remaining = [...windows.values()].filter(item => !item.frame.hidden).sort((left, right) => Number(right.frame.style.zIndex) - Number(left.frame.style.zIndex));
    if (remaining.length) focusWindow(remaining[0]);
    else {
      focusedEntry = null;
      updateDockState();
      entry.dock.focus({ preventScroll: true });
    }
    updateEmptyState();
  }
  function toggleMaximize(entry) {
    const next = !entry.frame.classList.contains('is-maximized');
    entry.frame.classList.toggle('is-maximized', next);
    entry.maxButton.setAttribute('aria-pressed', String(next));
    entry.maxButton.replaceChildren(svgIcon(next ? 'restore' : 'maximize'));
    if (!next) fitWindow(entry);
  }
  function windowButton(parent, title, iconName, action) {
    const control = el('button', null, parent); control.type = 'button';
    control.title = title; control.setAttribute('aria-label', title);
    control.append(svgIcon(iconName));
    control.addEventListener('click', action);
    return control;
  }
  document.querySelectorAll('.page').forEach(content => {
    const name = content.dataset.page;
    const title = content.querySelector('h1').textContent;
    const frame = el('section', null, main); frame.className = 'rre-window'; frame.hidden = true;
    frame.id = `window-${name}`; frame.dataset.tool = name; frame.setAttribute('role', 'region');
    frame.setAttribute('aria-labelledby', `window-title-${name} window-subtitle-${name}`);
    const bar = el('div', null, frame); bar.className = 'window-bar'; bar.tabIndex = 0;
    bar.setAttribute('aria-label', `${title} — ${t('Move with arrow keys')}`);
    const titles = el('div', null, bar); titles.className = 'titlebar-titles';
    const appTitle = el('h2', 'RRE', titles); appTitle.className = 'titlebar-title'; appTitle.id = `window-title-${name}`;
    const subtitle = el('p', title, titles); subtitle.className = 'titlebar-subtitle'; subtitle.id = `window-subtitle-${name}`;
    const controls = el('div', null, bar); controls.className = 'window-controls';
    const entry = { name, title, content, frame, bar, opened: false, loaded: false, loading: null, positionSet: false };
    windowButton(controls, t('Minimize'), 'minimize', () => hideWindow(entry, false));
    entry.maxButton = windowButton(controls, t('Maximize / restore'), 'maximize', () => toggleMaximize(entry));
    entry.maxButton.setAttribute('aria-pressed', 'false');
    windowButton(controls, t('Close'), 'close', () => hideWindow(entry, true));
    const pageHeading = content.querySelector('h1');
    const pageIntro = content.querySelector('p');
    const pageHead = document.createElement('header'); pageHead.className = 'page-head';
    const pageCopy = el('div', null, pageHead); pageCopy.className = 'page-head__copy';
    pageCopy.append(pageHeading, pageIntro);
    const pageActions = el('div', null, pageHead); pageActions.className = 'page-head__actions';
    content.prepend(pageHead);
    const meta = el('div', null, pageActions); meta.className = 'toolbar-meta';
    entry.metaText = el('span', t('Not loaded yet'), meta);
    entry.refreshButton = plainButton(pageActions, t('Refresh'), () => loadWindow(name), { iconName: 'refresh', small: true, title: t('Refresh') });
    entry.refreshButton.classList.add('toolbar-refresh');
    content.hidden = false; frame.append(content);
    const resize = el('span', null, frame); resize.className = 'window-resize'; resize.setAttribute('aria-hidden', 'true');
    entry.dock = null;
    windows.set(name, entry);

    frame.addEventListener('pointerdown', () => focusWindow(entry, false));
    frame.addEventListener('focusin', () => focusWindow(entry, false));
    bar.addEventListener('dblclick', event => { if (!event.target.closest('button')) toggleMaximize(entry); });
    let drag = null;
    bar.addEventListener('pointerdown', event => {
      if (event.button !== 0 || event.target.closest('button') || frame.classList.contains('is-maximized') || matchMedia('(max-width: 650px)').matches) return;
      drag = { x: event.clientX, y: event.clientY, left: parseFloat(frame.style.left) || 0, top: parseFloat(frame.style.top) || 0 };
      bar.setPointerCapture(event.pointerId); event.preventDefault(); focusWindow(entry); entry.positionSet = true;
    });
    bar.addEventListener('pointermove', event => {
      if (!drag) return;
      frame.style.left = `${drag.left + event.clientX - drag.x}px`;
      frame.style.top = `${drag.top + event.clientY - drag.y}px`;
      fitWindow(entry);
    });
    ['pointerup', 'pointercancel', 'lostpointercapture'].forEach(type => bar.addEventListener(type, () => { drag = null; }));
    bar.addEventListener('keydown', event => {
      if (event.target !== bar || !['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(event.key) || frame.classList.contains('is-maximized')) return;
      event.preventDefault();
      const step = event.shiftKey ? 40 : 10;
      frame.style.left = `${(parseFloat(frame.style.left) || 0) + (event.key === 'ArrowLeft' ? -step : event.key === 'ArrowRight' ? step : 0)}px`;
      frame.style.top = `${(parseFloat(frame.style.top) || 0) + (event.key === 'ArrowUp' ? -step : event.key === 'ArrowDown' ? step : 0)}px`;
      entry.positionSet = true; fitWindow(entry);
    });
    let sizing = null;
    resize.addEventListener('pointerdown', event => {
      if (event.button !== 0 || frame.classList.contains('is-maximized') || matchMedia('(max-width: 650px)').matches) return;
      sizing = { x: event.clientX, y: event.clientY, width: frame.offsetWidth, height: frame.offsetHeight, left: parseFloat(frame.style.left) || 0, top: parseFloat(frame.style.top) || 0 };
      resize.setPointerCapture(event.pointerId); event.preventDefault(); focusWindow(entry, false); entry.positionSet = true;
    });
    resize.addEventListener('pointermove', event => {
      if (!sizing) return;
      const maxWidth = Math.max(MIN_WIDTH, main.clientWidth - sizing.left);
      const maxHeight = Math.max(MIN_HEIGHT, main.clientHeight - sizing.top);
      frame.style.width = `${Math.max(MIN_WIDTH, Math.min(sizing.width + event.clientX - sizing.x, maxWidth))}px`;
      frame.style.height = `${Math.max(MIN_HEIGHT, Math.min(sizing.height + event.clientY - sizing.y, maxHeight))}px`;
      fitWindow(entry);
    });
    ['pointerup', 'pointercancel', 'lostpointercapture'].forEach(type => resize.addEventListener(type, () => { sizing = null; }));
  });

  // Build the dock in a deliberate order; each tool keeps its full window title
  // while the dock uses a compact label.
  TOOL_META.forEach(([name, dockLabel, iconName]) => {
    const entry = windows.get(name);
    if (!entry) return;
    const link = el('button', null, dock); link.type = 'button'; link.className = 'dock-item';
    link.setAttribute('aria-label', entry.title); link.title = entry.title; link.setAttribute('aria-controls', entry.frame.id); link.setAttribute('aria-expanded', 'false');
    const tile = el('span', null, link); tile.className = 'dock-icon'; tile.append(svgIcon(iconName));
    el('span', t(dockLabel), link).className = 'dock-label';
    if (name === 'terminal') link.hidden = true;
    entry.dock = link;
    link.addEventListener('click', () => openWindow(name));
  });
  const dockDivider = el('span', null, dock); dockDivider.className = 'dock-divider'; dockDivider.setAttribute('aria-hidden', 'true');
  (function () {
    const entry = windows.get('control');
    if (!entry) return;
    const item = el('button', null, dock); item.type = 'button'; item.className = 'dock-item';
    item.setAttribute('aria-label', t('Exit')); item.title = t('Exit');
    const tile = el('span', null, item); tile.className = 'dock-icon'; tile.append(svgIcon('exit'));
    el('span', t('Exit'), item).className = 'dock-label';
    item.addEventListener('click', () => { location.href = '/'; });
  })();
  dock.addEventListener('keydown', event => {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    const buttons = [...dock.querySelectorAll('button')];
    const index = buttons.indexOf(document.activeElement); if (index < 0) return;
    event.preventDefault();
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : (index + (event.key === 'ArrowRight' ? 1 : -1) + buttons.length) % buttons.length;
    buttons[next].focus();
  });

  function loadWindow(name) {
    const entry = windows.get(name);
    if (!entry) return Promise.resolve();
    if (entry.loading) return entry.loading;
    delete entry.content.dataset.maintenancePending;
    entry.content.setAttribute('aria-busy', 'true');
    entry.refreshButton.classList.add('is-busy'); entry.refreshButton.disabled = true;
    entry.metaText.textContent = t('Refreshing…');
    renderSkeletonFor(name);
    entry.loading = (async () => {
      try {
        await LOADERS[name]();
        entry.loaded = true;
        entry.metaText.textContent = `${t('Updated')} ${new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`;
      } catch (error) {
        entry.metaText.textContent = t('Could not refresh');
        renderPageError(name, error);
        notify(errorText(error), 'error', { sticky: true });
      } finally {
        entry.content.setAttribute('aria-busy', 'false');
        entry.refreshButton.classList.remove('is-busy'); entry.refreshButton.disabled = false;
        entry.loading = null;
      }
    })();
    return entry.loading;
  }
  async function openWindow(name) {
    const entry = windows.get(name);
    if (!entry) return;
    if (name === 'terminal' && !accessInfo.rootTerminal) return;
    if (entry.frame.hidden) {
      entry.frame.hidden = false;
      entry.opened = true;
      if (!entry.positionSet) positionInitial(entry);
      else fitWindow(entry);
    }
    updateEmptyState();
    focusWindow(entry);
    return loadWindow(name);
  }

  if (healthChip) healthChip.addEventListener('click', () => openWindow('control'));
  const brandHome = document.getElementById('brand-home');
  if (brandHome) brandHome.addEventListener('click', () => openWindow('control'));
  const headerExit = document.getElementById('header-exit');
  if (headerExit) {
    headerExit.setAttribute('aria-label', t('Exit'));
    headerExit.title = t('Exit');
    headerExit.addEventListener('click', () => { location.href = '/'; });
  }
  window.addEventListener('resize', () => windows.forEach(fitWindow));
  updateClock();
  setInterval(updateClock, 15000);
  async function pollHealth() {
    if (document.hidden || !document.body.classList.contains('is-authenticated')) return;
    try {
      const status = await api('/api/v1/recovery/status');
      if (status.level === 'error') setHealth('error', t('Needs attention'));
      else if (status.level === 'warning') setHealth('warning', t('Needs attention'));
      else setHealth('ok', t('All clear'));
    } catch (error) { /* the overview keeps its own error state */ }
  }
  document.addEventListener('visibilitychange', () => { if (!document.hidden) pollHealth(); });
  const search = new URLSearchParams(location.search);
  if (search.has('reason') || search.has('state')) handover(search);
  checkRecoveryAuth();
})();

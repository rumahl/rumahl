/* Injected into proxied container app documents so file pickers open the
   rumahl OS Files dialog instead of the browser/OS native picker. The script
   runs inside the app iframe and only talks to its parent window. */
(() => {
  if (window.__rumahlFileBridgeInstalled || window.parent === window) return;
  window.__rumahlFileBridgeInstalled = true;

  const pending = new Map();
  let sequence = 0;

  function abortError(message) {
    try { return new DOMException(message, 'AbortError'); }
    catch { const error = new Error(message); error.name = 'AbortError'; return error; }
  }

  function requestFiles(options) {
    const request = options || {};
    return new Promise((resolve, reject) => {
      if (window.parent === window) { reject(abortError('No parent window')); return; }
      const id = `rumahl-${Date.now().toString(36)}-${++sequence}`;
      const timer = setTimeout(() => {
        if (pending.delete(id)) reject(abortError('The file picker request timed out.'));
      }, 10 * 60 * 1000);
      const settle = {
        resolve(files) { clearTimeout(timer); resolve(files); },
        reject(error) { clearTimeout(timer); reject(error); }
      };
      pending.set(id, settle);
      try {
        window.parent.postMessage({
          type: 'rumahl:iframe-file-picker',
          id,
          multiple: request.multiple === true,
          accept: typeof request.accept === 'string' ? request.accept.slice(0, 512) : ''
        }, '*');
      } catch (error) {
        pending.delete(id);
        settle.reject(error);
      }
    });
  }

  window.addEventListener('message', event => {
    if (event.source !== window.parent) return;
    const data = event.data;
    if (!data || data.type !== 'rumahl:iframe-file-picker-result' || typeof data.id !== 'string') return;
    const settle = pending.get(data.id);
    if (!settle) return;
    pending.delete(data.id);
    if (data.cancelled || !Array.isArray(data.files)) {
      settle.reject(abortError('The user aborted a request.'));
      return;
    }
    try {
      const files = data.files.map(item => new File(
        [item.data],
        typeof item.name === 'string' && item.name ? item.name : 'file',
        {
          type: typeof item.type === 'string' ? item.type : '',
          lastModified: typeof item.lastModified === 'number' ? item.lastModified : Date.now()
        }
      ));
      settle.resolve(files);
    } catch (error) {
      settle.reject(error);
    }
  });

  function applyFiles(input, files) {
    if (!files.length) return;
    try {
      if (typeof DataTransfer === 'function') {
        const transfer = new DataTransfer();
        for (const file of files) transfer.items.add(file);
        try { input.files = transfer.files; } catch { /* fallback below */ }
        if (!input.files || input.files.length !== files.length) {
          try {
            Object.defineProperty(input, 'files', {
              configurable: true,
              get() { return transfer.files; }
            });
          } catch { /* the input still receives the change event */ }
        }
      }
    } catch { /* best effort: frameworks inspect event.target.files */ }
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  }

  const nativeClick = HTMLInputElement.prototype.click;
  HTMLInputElement.prototype.click = function patchedClick() {
    if (this && this.type === 'file') {
      const input = this;
      requestFiles({ multiple: input.multiple, accept: input.accept })
        .then(files => applyFiles(input, files))
        .catch(() => undefined);
      return undefined;
    }
    return nativeClick.apply(this, arguments);
  };

  const nativeShowPicker = HTMLInputElement.prototype.showPicker;
  if (typeof nativeShowPicker === 'function') {
    HTMLInputElement.prototype.showPicker = function patchedShowPicker() {
      if (this && this.type === 'file') {
        const input = this;
        requestFiles({ multiple: input.multiple, accept: input.accept })
          .then(files => applyFiles(input, files))
          .catch(() => undefined);
        return undefined;
      }
      return nativeShowPicker.apply(this, arguments);
    };
  }

  function acceptFromTypes(types) {
    if (!Array.isArray(types)) return '';
    const tokens = [];
    for (const type of types) {
      if (!type || typeof type !== 'object') continue;
      if (typeof type.accept === 'object' && type.accept) {
        for (const [mime, extensions] of Object.entries(type.accept)) {
          if (Array.isArray(extensions)) {
            for (const extension of extensions) {
              if (typeof extension === 'string' && /^\.[A-Za-z0-9._+-]+$/.test(extension)) tokens.push(extension);
            }
          } else if (mime.startsWith('image/')) {
            tokens.push('image/*');
          } else if (mime.startsWith('video/')) {
            tokens.push('video/*');
          }
        }
      }
    }
    return [...new Set(tokens)].join(',');
  }

  window.showOpenFilePicker = function showOpenFilePicker(options) {
    const request = options || {};
    return requestFiles({
      multiple: request.multiple === true,
      accept: acceptFromTypes(request.types)
    }).then(files => files.map(file => {
      const handle = {
        kind: 'file',
        name: file.name,
        getFile() { return Promise.resolve(file); },
        queryPermission() { return Promise.resolve('granted'); },
        requestPermission() { return Promise.resolve('granted'); },
        isSameEntry(other) { return Boolean(other && other.__rumahlFile === file); },
        createWritable() { return Promise.reject(new DOMException('Read-only', 'NotAllowedError')); }
      };
      try { Object.defineProperty(handle, '__rumahlFile', { value: file }); } catch { /* optional marker */ }
      return handle;
    }));
  };
})();

/* Registration failure must never prevent login or shell startup. */
(() => {
  if (window.top !== window.self || !window.isSecureContext || !('serviceWorker' in navigator)) return;
  // Browsers require a trusted TLS certificate (or localhost). On an untrusted
  // LAN certificate registration is refused by the browser itself; startup and
  // recovery screens work without the worker, so keep this best-effort silent.
  navigator.serviceWorker.register('/service-worker.js', { scope: '/', updateViaCache: 'none' }).catch(() => { /* optional */ });
})();

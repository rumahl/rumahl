/** A still of a stream window's current video frame, for the dock/overview.
 * The stream iframe is same-origin and its video is not cross-origin, so the
 * frame can be drawn into a local canvas without leaking the stream into the
 * shell DOM. A frame that is not decodable yet returns null, which lets the
 * caller reuse the last good still or fall back to the icon. */
export function captureStreamStill(source: HTMLElement): string | null {
  const frame = source.querySelector("iframe");
  let video: HTMLVideoElement | null;
  try {
    video = frame?.contentWindow?.document?.querySelector("video") ?? null;
  } catch {
    return null;
  }
  if (!video || video.readyState < 2 || video.videoWidth <= 0 || video.videoHeight <= 0) return null;
  const canvas = document.createElement("canvas");
  canvas.width = video.videoWidth;
  canvas.height = video.videoHeight;
  const context = canvas.getContext("2d");
  if (!context) return null;
  try {
    context.drawImage(video, 0, 0);
  } catch {
    return null;
  }
  return canvas.toDataURL("image/png");
}

/** Mount a captured stream frame as the preview image. */
export function streamStillPreview(src: string): HTMLElement {
  const image = document.createElement("img");
  image.src = src;
  image.alt = "";
  image.draggable = false;
  image.style.width = "100%";
  image.style.height = "100%";
  image.style.objectFit = "contain";
  const wrapper = document.createElement("div");
  wrapper.style.width = "100%";
  wrapper.style.height = "100%";
  wrapper.style.background = "#050505";
  wrapper.append(image);
  return wrapper;
}

/** A non-interactive copy of already rendered first-party content. Never mount
 * another app instance or inspect a sandboxed frame to build an overview. */
export function cloneWindowPreview(source: HTMLElement): HTMLElement | null {
  if (source.querySelector("iframe, object, embed")) return null;
  const copy = source.cloneNode(true) as HTMLElement;
  copy.querySelectorAll("script, style, link, iframe, object, embed, video, audio, canvas, [hidden]").forEach(node => node.remove());
  for (const node of [copy, ...copy.querySelectorAll("*")]) {
    for (const attribute of [...node.attributes]) {
      if (/^on/i.test(attribute.name) || ["id", "name", "for", "autofocus", "href", "srcdoc", "form", "formaction"].includes(attribute.name)) node.removeAttribute(attribute.name);
    }
    if (node instanceof HTMLInputElement) { node.value = ""; node.removeAttribute("value"); node.disabled = true; }
    if (node instanceof HTMLTextAreaElement) { node.value = ""; node.textContent = ""; node.disabled = true; }
    if (node instanceof HTMLSelectElement) node.disabled = true;
    if (node.hasAttribute("contenteditable")) { node.textContent = ""; node.removeAttribute("contenteditable"); }
  }
  copy.inert = true;
  copy.setAttribute("aria-hidden", "true");
  return copy;
}

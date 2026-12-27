/** Raise a palette colour to full saturation at a plush-friendly lightness. */
export function saturatedHex(hex: string): string {
  const value = /^#([0-9a-f]{6})$/i.exec(hex);
  if (!value) return hex;
  const number = Number.parseInt(value[1]!, 16);
  const red = ((number >> 16) & 255) / 255;
  const green = ((number >> 8) & 255) / 255;
  const blue = (number & 255) / 255;
  const max = Math.max(red, green, blue);
  const min = Math.min(red, green, blue);
  const lightness = (max + min) / 2;
  if (max === min) return hex;
  const delta = max - min;
  let hue: number;
  if (max === red) hue = (green - blue) / delta + (green < blue ? 6 : 0);
  else if (max === green) hue = (blue - red) / delta + 2;
  else hue = (red - green) / delta + 4;
  hue /= 6;
  const sat = 1;
  const light = Math.min(0.56, Math.max(0.42, lightness));
  const channel = (offset: number) => {
    const temp = offset < 0 ? offset + 1 : offset > 1 ? offset - 1 : offset;
    const amount = light <= 0.5 ? light * (1 + sat) : light + sat - light * sat;
    const base = light * 2 - amount;
    return Math.round(255 * (temp < 1 / 6
      ? base + (amount - base) * 6 * temp
      : temp < 1 / 2
        ? amount
        : temp < 2 / 3
          ? base + (amount - base) * (2 / 3 - temp) * 6
          : base));
  };
  return `#${channel(hue + 1 / 3).toString(16).padStart(2, "0")}${channel(hue).toString(16).padStart(2, "0")}${channel(hue - 1 / 3).toString(16).padStart(2, "0")}`;
}

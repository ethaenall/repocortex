// A schematic of the repository, with the three files from the replay
// overlaid in HTML. Render the fine threads once, not on every animation frame.
export function drawCortex(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const c = ctx;
  const scale = 2;
  canvas.width = 900 * scale;
  canvas.height = 780 * scale;
  c.scale(scale, scale);
  c.translate(450, 390);
  const tau = 2 * Math.PI;
  let seed = 8271;
  const random = () =>
    (seed = (Math.imul(1664525, seed) + 1013904223) >>> 0) / 4294967296;
  const jitter = () => random() + random() + random() - 1.5;
  const aqua = "95,255,213",
    ice = "201,255,251",
    blue = "54,166,202";
  const ink = (color: string, a: number) =>
    "rgba(" + color + "," + Math.min(1, a) + ")";
  function glow(
    x: number,
    y: number,
    radius: number,
    color: string,
    opacity: number,
  ) {
    const light = c.createRadialGradient(x, y, 0, x, y, radius);
    light.addColorStop(0, ink(color, opacity));
    light.addColorStop(0.32, ink(color, opacity * 0.35));
    light.addColorStop(1, ink(color, 0));
    c.fillStyle = light;
    c.fillRect(x - radius, y - radius, 2 * radius, 2 * radius);
  }
  function dot(
    x: number,
    y: number,
    r: number,
    color: string,
    opacity: number,
  ) {
    if (r > 1.25) glow(x, y, r * 7, color, 0.26 * opacity);
    c.beginPath();
    c.arc(x, y, r, 0, tau);
    c.fillStyle = ink(color, opacity);
    c.fill();
  }

  c.globalCompositeOperation = "lighter";
  glow(0, 0, 365, "5,94,84", 0.31);
  glow(-153, -130, 210, "9,139,122", 0.24);
  glow(140, 105, 227, "13,105,133", 0.28);
  for (let i = 0; i < 1600; i++) {
    const x = jitter() * 370,
      y = jitter() * 295;
    dot(
      x,
      y,
      0.25 + random() ** 4 * 1.1,
      random() > 0.6 ? ice : aqua,
      random() * 0.68,
    );
  }
  // Project bands of a rippled sphere. Adjacent strands follow the same
  // path but dissolve into individual grains at the edges.
  function project(u: number, v: number, tilt: number, spread: number) {
    const latitude =
      v + 0.14 * Math.sin(3 * u + v * 4) + 0.08 * Math.cos(u * 5 - v * 3);
    const radius =
      282 + 13 * Math.sin(5 * u + 6 * v) + 7 * Math.cos(8 * v - 2 * u) + spread;
    const x = radius * Math.cos(latitude) * Math.cos(u);
    const y = radius * Math.sin(latitude);
    const z = Math.sin(u) * Math.cos(latitude);
    const h = y * 0.92 + z * radius * 0.39;
    return [
      x * Math.cos(tilt) - h * Math.sin(tilt),
      x * Math.sin(tilt) + h * Math.cos(tilt),
      z,
    ];
  }
  for (const [latitude, tilt, width, count] of [
    [-0.83, -0.51, 0.14, 58],
    [-0.34, -0.51, 0.27, 72],
    [0.38, -0.51, 0.21, 85],
    [0.92, -0.51, 0.13, 48],
    [-0.4, 1.12, 0.31, 38],
    [0.1, 1.12, 0.21, 37],
    [0.76, 1.12, 0.29, 44],
  ]) {
    for (let i = 0; i < count; i++) {
      const v = latitude + width * jitter(),
        fuzz = jitter() * 18;
      const color = random() < 0.22 ? blue : aqua;
      const begin = random() * tau;
      c.beginPath();
      for (let k = 0; k <= 120; k++) {
        const [x, y] = project(begin + (k * tau) / 120, v, tilt, fuzz);
        c.lineTo(x, y);
      }
      c.strokeStyle = ink(color, 0.017 + random() ** 3 * 0.075);
      c.lineWidth = 0.58;
      c.stroke();
      c.fillStyle = ink(color, 0.14 + random() * 0.55);
      for (let k = 0; k < 163; k++) {
        const [x, y, z] = project(
          random() * tau,
          v,
          tilt,
          fuzz + jitter() * 10,
        );
        const r = (0.4 + random() ** 3 * 1.4) * (z * 0.35 + 0.86);
        c.fillRect(x, y, r, r);
      }
    }
  }
  // Short links and junctions form the graph inside the long filaments.
  const nodes: number[][] = [];
  for (let i = 0; i < 630; i++) {
    const a = random() * tau,
      r = random() ** 0.39 * 287 + jitter() * 27;
    const x = Math.cos(a) * r,
      y = Math.sin(a) * r;
    c.beginPath();
    for (const [u, v] of nodes) {
      if ((u - x) ** 2 + (v - y) ** 2 < 74 ** 2 && random() < 0.32) {
        c.moveTo(x, y);
        c.lineTo(u, v);
      }
    }
    c.strokeStyle = ink(aqua, 0.05 + random() * 0.29);
    c.lineWidth = 0.65;
    c.stroke();
    nodes.push([x, y]);
    dot(
      x,
      y,
      0.5 + random() ** 4 * 2.3,
      random() > 0.5 ? aqua : ice,
      random() * 0.73 + 0.21,
    );
  }
  for (const [rx, ry, angle] of [
    [415, 151, -0.45],
    [389, 170, -0.61],
    [383, 192, 0.68],
    [348, 210, 1.87],
    [320, 308, -0.15],
  ]) {
    c.save();
    c.rotate(angle);
    c.beginPath();
    c.ellipse(0, 0, rx, ry, 0, 0, tau);
    c.strokeStyle = ink(aqua, 0.31);
    c.lineWidth = 0.85;
    c.stroke();
    for (let i = 0; i < 7; i++) {
      const a = random() * tau;
      dot(
        Math.cos(a) * rx,
        Math.sin(a) * ry,
        0.9 + random() ** 3 * 2.7,
        ice,
        0.86,
      );
    }
    c.restore();
  }
}

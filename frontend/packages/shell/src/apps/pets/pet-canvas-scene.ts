import type * as THREE from "three";
import type { PetAccessory, PetConfig, PetFace, PetFurDensity, PetShape } from "./pet-model";

export const loadThree = () => import("three");
export type ThreeModule = Awaited<ReturnType<typeof loadThree>>;

interface Layout {
  frontZ: number;
  faceZ: number;
  eyeX: number;
  eyeY: number;
  mouthY: number;
  topY: number;
  bowY: number;
  halfWidth: number;
}

export interface PetSceneHandle {
  renderer: THREE.WebGLRenderer;
  scene: THREE.Scene;
  camera: THREE.PerspectiveCamera;
  root: THREE.Group;
  body: THREE.Group;
  face: THREE.Group;
  eyePivots: THREE.Group[];
  accessoryGroup: THREE.Group | null;
  shadow: THREE.Mesh;
  shadowMaterial: THREE.MeshBasicMaterial;
  shape: PetShape;
  layout: Layout;
  bigEyes: boolean;
  heart: THREE.BufferGeometry;
  extraGeometry: THREE.BufferGeometry[];
  materials: THREE.Material[];
  textures: THREE.Texture[];
  dispose: () => void;
}

const LAYOUTS: Record<PetShape, Layout> = {
  dot: { frontZ: 0.94, faceZ: 0.945, eyeX: 0.31, eyeY: 0.12, mouthY: -0.28, topY: 0.9, bowY: -0.58, halfWidth: 1 },
  cloud: { frontZ: 0.94, faceZ: 0.945, eyeX: 0.32, eyeY: 0.12, mouthY: -0.28, topY: 0.9, bowY: -0.58, halfWidth: 1.06 },
  flower: { frontZ: 0.94, faceZ: 0.945, eyeX: 0.32, eyeY: 0.12, mouthY: -0.28, topY: 0.9, bowY: -0.58, halfWidth: 1.04 },
  heart: { frontZ: 0.55, faceZ: 0.555, eyeX: 0.3, eyeY: 0.16, mouthY: -0.24, topY: 0.55, bowY: -0.46, halfWidth: 1.1 },
  frog: { frontZ: 0.9, faceZ: 0.95, eyeX: 0.55, eyeY: 0.68, mouthY: -0.28, topY: 0.95, bowY: -0.55, halfWidth: 1.08 },
  dog: { frontZ: 0.95, faceZ: 0.955, eyeX: 0.31, eyeY: 0.12, mouthY: -0.28, topY: 0.94, bowY: -0.58, halfWidth: 1.05 },
  cat: { frontZ: 0.95, faceZ: 0.955, eyeX: 0.3, eyeY: 0.12, mouthY: -0.28, topY: 1.02, bowY: -0.58, halfWidth: 1.02 },
  triangle: { frontZ: 0.54, faceZ: 0.545, eyeX: 0.28, eyeY: 0.2, mouthY: -0.2, topY: 0.55, bowY: -0.5, halfWidth: 1 },
  capsule: { frontZ: 0.9, faceZ: 0.905, eyeX: 0.36, eyeY: 0.04, mouthY: -0.24, topY: 0.55, bowY: -0.4, halfWidth: 1.32 },
  butterfly: { frontZ: 0.9, faceZ: 0.905, eyeX: 0.33, eyeY: 0.1, mouthY: -0.28, topY: 0.85, bowY: -0.5, halfWidth: 1.12 },
  scalloped: { frontZ: 0.92, faceZ: 0.925, eyeX: 0.31, eyeY: 0.12, mouthY: -0.28, topY: 0.9, bowY: -0.55, halfWidth: 1.08 },
  diamond: { frontZ: 0.55, faceZ: 0.555, eyeX: 0.3, eyeY: 0.14, mouthY: -0.2, topY: 0.55, bowY: -0.46, halfWidth: 1 }
};

function colorize(T: ThreeModule, value: string, saturation = 0.18, vivid = false): THREE.Color {
  const color = new T.Color(value);
  if (vivid) {
    const hsl = { h: 0, s: 0, l: 0 };
    color.getHSL(hsl);
    if (hsl.s > 0.05) color.setHSL(hsl.h, 1, Math.min(0.58, Math.max(0.42, hsl.l)));
  } else {
    color.offsetHSL(0, saturation, -0.02);
  }
  return color;
}

const FUR_CACHE = new Map<PetFurDensity, { color: THREE.CanvasTexture; normal: THREE.CanvasTexture }>();

function furTexture(T: ThreeModule, density: PetFurDensity, size = 512): { color: THREE.CanvasTexture; normal: THREE.CanvasTexture } {
  const cached = FUR_CACHE.get(density);
  if (cached) return cached;
  const colorCanvas = document.createElement("canvas");
  colorCanvas.width = colorCanvas.height = size;
  const colorContext = colorCanvas.getContext("2d");
  if (colorContext) {
    colorContext.fillStyle = "#ffffff";
    colorContext.fillRect(0, 0, size, size);
    const fibers = density === "soft" ? 7000 : density === "shaggy" ? 18000 : 12000;
    for (let index = 0; index < fibers; index += 1) {
      const x = Math.random() * size;
      const y = Math.random() * size;
      const length = density === "shaggy" ? 5 + Math.random() * 10 : 3 + Math.random() * 8;
      const drift = (Math.random() - 0.5) * 3;
      const shade = density === "soft" ? 190 + Math.floor(Math.random() * 50) : 175 + Math.floor(Math.random() * 65);
      colorContext.strokeStyle = `#${shade.toString(16).padStart(2, "0").repeat(3)}`;
      colorContext.globalAlpha = 0.4 + Math.random() * 0.28;
      colorContext.lineWidth = 0.5 + Math.random() * 0.9;
      colorContext.beginPath();
      colorContext.moveTo(x, y);
      colorContext.lineTo(x + drift, y - length);
      colorContext.stroke();
    }
  }
  const normalCanvas = document.createElement("canvas");
  normalCanvas.width = normalCanvas.height = size;
  const normalContext = normalCanvas.getContext("2d");
  if (colorContext && normalContext) {
    const source = colorContext.getImageData(0, 0, size, size).data;
    const normal = normalContext.createImageData(size, size);
    const height = (x: number, y: number) => {
      const wx = (x + size) % size;
      const wy = (y + size) % size;
      const index = (wy * size + wx) * 4;
      return (source[index]! + source[index + 1]! + source[index + 2]!) / 3;
    };
    for (let y = 0; y < size; y += 1) {
      for (let x = 0; x < size; x += 1) {
        const index = (y * size + x) * 4;
        const dx = (height(x + 1, y) - height(x - 1, y)) * 3.4;
        const dy = (height(x, y + 1) - height(x, y - 1)) * 3.4;
        normal.data[index] = Math.max(0, Math.min(255, 128 + dx));
        normal.data[index + 1] = Math.max(0, Math.min(255, 128 + dy));
        normal.data[index + 2] = 255;
        normal.data[index + 3] = 255;
      }
    }
    normalContext.putImageData(normal, 0, 0);
  }
  const color = new T.CanvasTexture(colorCanvas);
  color.colorSpace = T.SRGBColorSpace;
  color.wrapS = T.RepeatWrapping;
  color.wrapT = T.RepeatWrapping;
  color.repeat.set(1.6, 1.6);
  color.anisotropy = 8;
  const normal = new T.CanvasTexture(normalCanvas);
  normal.wrapS = T.RepeatWrapping;
  normal.wrapT = T.RepeatWrapping;
  normal.repeat.set(1.6, 1.6);
  normal.anisotropy = 8;
  const result = { color, normal };
  FUR_CACHE.set(density, result);
  return result;
}


function environmentTexture(T: ThreeModule): THREE.CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 64;
  canvas.height = 64;
  const context = canvas.getContext("2d");
  if (context) {
    const gradient = context.createLinearGradient(0, 0, 0, 64);
    gradient.addColorStop(0, "#ffffff");
    gradient.addColorStop(0.4, "#eef4ff");
    gradient.addColorStop(0.75, "#b4c2d9");
    gradient.addColorStop(1, "#5b6376");
    context.fillStyle = gradient;
    context.fillRect(0, 0, 64, 64);
  }
  const texture = new T.CanvasTexture(canvas);
  texture.mapping = T.EquirectangularReflectionMapping;
  texture.colorSpace = T.SRGBColorSpace;
  return texture;
}

function lobedSphere(T: ThreeModule, lobes: number, amount: number): THREE.BufferGeometry {
  const geometry = new T.SphereGeometry(1, 108, 72);
  const position = geometry.attributes.position!;
  for (let index = 0; index < position.count; index += 1) {
    const x = position.getX(index);
    const y = position.getY(index);
    const z = position.getZ(index);
    const angle = Math.atan2(y, x);
    const taper = 1 - Math.min(0.48, Math.abs(z) * 0.48);
    const radius = 1 + amount * Math.cos(lobes * angle) * taper;
    position.setX(index, x * radius);
    position.setY(index, y * radius);
  }
  geometry.computeVertexNormals();
  return geometry;
}

function heartEyeGeometry(T: ThreeModule): THREE.BufferGeometry {
  const shape = new T.Shape();
  shape.moveTo(0, -0.18);
  shape.bezierCurveTo(-0.34, 0.05, -0.3, 0.34, -0.04, 0.2);
  shape.bezierCurveTo(-0.01, 0.18, 0, 0.16, 0, 0.14);
  shape.bezierCurveTo(0, 0.16, 0.01, 0.18, 0.04, 0.2);
  shape.bezierCurveTo(0.3, 0.34, 0.34, 0.05, 0, -0.18);
  shape.closePath();
  const geometry = new T.ExtrudeGeometry(shape, {
    depth: 0.05,
    bevelEnabled: true,
    bevelThickness: 0.018,
    bevelSize: 0.018,
    bevelSegments: 2
  });
  geometry.center();
  return geometry;
}

function heartGeometry(T: ThreeModule): THREE.BufferGeometry {
  const shape = new T.Shape();
  const points: THREE.Vector2[] = [];
  for (let step = 0; step <= 96; step += 1) {
    const t = (step / 96) * Math.PI * 2;
    const x = 16 * Math.sin(t) ** 3 * 0.068;
    const y = (13 * Math.cos(t) - 5 * Math.cos(2 * t) - 2 * Math.cos(3 * t) - Math.cos(4 * t)) * 0.068;
    points.push(new T.Vector2(x, y));
  }
  shape.setFromPoints(points);
  const geometry = new T.ExtrudeGeometry(shape, {
    depth: 0.62,
    bevelEnabled: true,
    bevelThickness: 0.24,
    bevelSize: 0.22,
    bevelSegments: 10,
    curveSegments: 96
  });
  geometry.center();
  return geometry;
}


function roundedShapeGeometry(T: ThreeModule, points: readonly [number, number][], radius: number): THREE.BufferGeometry {
  const vectors = points.map(([x, y]) => new T.Vector2(x, y));
  const shape = new T.Shape();
  const count = vectors.length;
  for (let index = 0; index < count; index += 1) {
    const current = vectors[index]!;
    const previous = vectors[(index - 1 + count) % count]!;
    const next = vectors[(index + 1) % count]!;
    const toPrevious = previous.clone().sub(current).normalize().multiplyScalar(radius);
    const toNext = next.clone().sub(current).normalize().multiplyScalar(radius);
    const start = current.clone().add(toPrevious);
    const end = current.clone().add(toNext);
    if (index === 0) shape.moveTo(start.x, start.y);
    else shape.lineTo(start.x, start.y);
    shape.quadraticCurveTo(current.x, current.y, end.x, end.y);
  }
  shape.closePath();
  const geometry = new T.ExtrudeGeometry(shape, {
    depth: 0.62,
    bevelEnabled: true,
    bevelThickness: 0.22,
    bevelSize: 0.18,
    bevelSegments: 10,
    curveSegments: 88
  });
  geometry.center();
  return geometry;
}

function bodyGeometry(T: ThreeModule, shape: PetShape): { geometry: THREE.BufferGeometry; scale: [number, number, number] } {
  if (shape === "heart") return { geometry: heartGeometry(T), scale: [1.02, 1.02, 1.02] };
  if (shape === "triangle") return { geometry: roundedShapeGeometry(T, [[0, 1.02], [-0.94, -0.74], [0.94, -0.74]], 0.22), scale: [1, 1, 1] };
  if (shape === "diamond") return { geometry: roundedShapeGeometry(T, [[0, 1.02], [0.94, 0], [0, -1.02], [-0.94, 0]], 0.2), scale: [1, 1, 1] };
  if (shape === "capsule") return { geometry: new T.SphereGeometry(1, 80, 56), scale: [1.3, 0.72, 0.94] };
  if (shape === "cloud") return { geometry: lobedSphere(T, 6, 0.1), scale: [1.06, 0.98, 0.96] };
  if (shape === "flower") return { geometry: lobedSphere(T, 6, 0.09), scale: [1.04, 1, 0.96] };
  if (shape === "butterfly") return { geometry: lobedSphere(T, 4, 0.12), scale: [1.1, 0.96, 0.92] };
  if (shape === "scalloped") return { geometry: lobedSphere(T, 12, 0.045), scale: [1.07, 1, 0.94] };
  if (shape === "frog") return { geometry: new T.SphereGeometry(1, 72, 52), scale: [1.08, 0.92, 0.92] };
  if (shape === "dog") return { geometry: new T.SphereGeometry(1, 72, 52), scale: [1.03, 0.96, 0.95] };
  if (shape === "cat") return { geometry: new T.SphereGeometry(1, 72, 52), scale: [1.02, 0.95, 0.94] };
  return { geometry: new T.SphereGeometry(1, 72, 52), scale: [1, 0.97, 0.95] };
}

function addMesh(
  T: ThreeModule,
  parent: THREE.Object3D,
  geometry: THREE.BufferGeometry,
  material: THREE.Material,
  options: { position?: [number, number, number]; scale?: [number, number, number]; rotation?: [number, number, number] } = {}
): THREE.Mesh {
  const mesh = new T.Mesh(geometry, material);
  const [x, y, z] = options.position ?? [0, 0, 0];
  mesh.position.set(x, y, z);
  const [sx, sy, sz] = options.scale ?? [1, 1, 1];
  mesh.scale.set(sx, sy, sz);
  const [rx, ry, rz] = options.rotation ?? [0, 0, 0];
  mesh.rotation.set(rx, ry, rz);
  mesh.castShadow = true;
  mesh.receiveShadow = true;
  parent.add(mesh);
  return mesh;
}

/**
 * Finds the point and normal of the body surface directly in front of a
 * position on the body's front plane. Faces and accessories are mounted with
 * this so they stay glued to every shape (including lobed and extruded ones)
 * instead of hovering in front of it when the companion is turned.
 */
function surfaceHit(
  T: ThreeModule,
  mesh: THREE.Mesh,
  x: number,
  y: number
): { point: THREE.Vector3; normal: THREE.Vector3 } {
  const raycaster = new T.Raycaster();
  raycaster.set(new T.Vector3(x, y, 5), new T.Vector3(0, 0, -1));
  const hit = raycaster.intersectObject(mesh, false)[0];
  if (!hit || !hit.face) {
    return { point: new T.Vector3(x, y, 0.9), normal: new T.Vector3(0, 0, 1) };
  }
  const normal = hit.face.normal
    .clone()
    .applyMatrix3(new T.Matrix3().getNormalMatrix(mesh.matrixWorld))
    .normalize();
  return { point: hit.point.clone(), normal };
}

/** The highest point of the body near the middle, used for head accessories. */
function surfaceTop(T: ThreeModule, mesh: THREE.Mesh, x = 0.08, z = 0.08): { point: THREE.Vector3; normal: THREE.Vector3 } {
  const raycaster = new T.Raycaster(new T.Vector3(x, 6, z), new T.Vector3(0, -1, 0));
  const hit = raycaster.intersectObject(mesh, false)[0];
  if (!hit || !hit.face) {
    return { point: new T.Vector3(x, 1, z), normal: new T.Vector3(0, 1, 0) };
  }
  const normal = hit.face.normal
    .clone()
    .applyMatrix3(new T.Matrix3().getNormalMatrix(mesh.matrixWorld))
    .normalize();
  return { point: hit.point.clone(), normal };
}

/** Half-width and half-depth of the body at a height, for the scarf ring. */
function surfaceProfile(T: ThreeModule, mesh: THREE.Mesh, y: number): { rx: number; rz: number } {
  const cast = (from: [number, number, number], to: [number, number, number]) => {
    const raycaster = new T.Raycaster(new T.Vector3(...from), new T.Vector3(...to));
    return raycaster.intersectObject(mesh, false)[0]?.point.clone() ?? null;
  };
  const left = cast([-6, y, 0], [1, 0, 0]);
  const right = cast([6, y, 0], [-1, 0, 0]);
  const back = cast([0, y, -6], [0, 0, 1]);
  const front = cast([0, y, 6], [0, 0, -1]);
  if (!left || !right || !back || !front) return { rx: 0.72, rz: 0.66 };
  return { rx: Math.max(0.35, (right.x - left.x) / 2), rz: Math.max(0.32, (front.z - back.z) / 2) };
}

function addEyes(T: ThreeModule, handle: PetSceneHandle, face: PetFace) {
  const { bigEyes } = handle;
  const sphere = handle.extraGeometry[0] as THREE.SphereGeometry;
  const dark = handle.materials.find((material) => (material as THREE.MeshStandardMaterial).name === "eye-dark") as THREE.MeshStandardMaterial;
  const white = handle.materials.find((material) => (material as THREE.MeshStandardMaterial).name === "eye-white") as THREE.MeshStandardMaterial;
  const arc = handle.extraGeometry.find((geometry) => geometry.type === "TorusGeometry" && (geometry as THREE.TorusGeometry).parameters.arc === Math.PI) as THREE.TorusGeometry | undefined;

  if (bigEyes) {
    // Frog: large white eyes on the top bumps.
    for (const [index, side] of [-1, 1].entries()) {
      const pivot = handle.eyePivots[index]!;
      const squish = face === "sleepy" || face === "happy" || (face === "wink" && side === 1) || (face === "silly" && side === 1) ? 0.12 : 1;
      addMesh(T, pivot, sphere, white, { scale: [0.22, 0.26 * squish, 0.12] });
      if (face === "love") {
        addMesh(T, pivot, handle.heart, dark, { position: [0, 0, 0.11], scale: [0.55, 0.55, 0.5] });
      } else {
        const pupil = face === "surprised" ? 1.18 : 1;
        addMesh(T, pivot, sphere, dark, { position: [0, 0, 0.08], scale: [0.115 * pupil, 0.14 * pupil * squish, 0.07] });
        addMesh(T, pivot, sphere, white, { position: [0.05, 0.06, 0.12], scale: [0.045, 0.045, 0.03] });
      }
    }
    return;
  }

  for (const [index, side] of [-1, 1].entries()) {
    const pivot = handle.eyePivots[index]!;
    if (face === "happy" || (face === "wink" && side === 1) || (face === "silly" && side === 1)) {
      if (arc) addMesh(T, pivot, arc, dark, { rotation: [0, 0, 0] });
      continue;
    }
    if (face === "love") {
      // A pair of small hearts, tangent to the body like the normal eyes.
      addMesh(T, pivot, handle.heart, dark, { scale: [0.55, 0.55, 0.45] });
      continue;
    }
    if (face === "surprised") {
      addMesh(T, pivot, sphere, white, { scale: [0.225, 0.255, 0.02] });
      addMesh(T, pivot, sphere, dark, { position: [0, 0.01, 0.012], scale: [0.11, 0.135, 0.014] });
      continue;
    }
    if (face === "grumpy") {
      addMesh(T, pivot, sphere, dark, { position: [0, -0.02, 0], scale: [0.155, 0.115, 0.012] });
      addMesh(T, pivot, sphere, dark, { position: [0, 0.13, 0.006], scale: [0.18, 0.022, 0.014], rotation: [0, 0, side * 0.28] });
      continue;
    }
    const flat = face === "sleepy";
    addMesh(T, pivot, sphere, dark, { scale: [0.16, flat ? 0.045 : 0.2, 0.012] });
  }
}

export function updatePetFace(T: ThreeModule, handle: PetSceneHandle, face: PetFace) {
  for (const pivot of handle.eyePivots) pivot.clear();
  addEyes(T, handle, face);
}

function addAccessory(
  T: ThreeModule,
  handle: PetSceneHandle,
  bodyMesh: THREE.Mesh,
  accessory: PetAccessory,
  accent: THREE.MeshStandardMaterial
) {
  if (accessory === "none") return;
  const { layout, body, face } = handle;
  const group = new T.Group();
  const gold = new T.MeshStandardMaterial({ color: 0xffcf5c, roughness: 0.3, metalness: 0.45, emissive: 0x3b2600, emissiveIntensity: 0.2 });
  const leaf = new T.MeshStandardMaterial({ color: 0x6fbf68, roughness: 0.6 });
  const ink = new T.MeshStandardMaterial({ color: 0x24212a, roughness: 0.35 });
  handle.materials.push(gold, leaf, ink);
  const sphere = handle.extraGeometry[0] as THREE.SphereGeometry;
  const torus = handle.extraGeometry[1] as THREE.TorusGeometry;
  const forward = new T.Vector3(0, 0, 1);

  if (accessory === "glasses") {
    const y = handle.bigEyes ? layout.eyeY + 0.02 : layout.eyeY;
    if (handle.bigEyes) {
      const eyeZ = 0.82;
      addMesh(T, group, torus, ink, { position: [-layout.eyeX, y, eyeZ], scale: [0.25, 0.22, 0.5] });
      addMesh(T, group, torus, ink, { position: [layout.eyeX, y, eyeZ], scale: [0.25, 0.22, 0.5] });
      addMesh(T, group, sphere, ink, { position: [0, y, eyeZ], scale: [0.46, 0.03, 0.03] });
    } else {
      for (const side of [-1, 1] as const) {
        const hit = surfaceHit(T, bodyMesh, side * layout.eyeX, y);
        const lens = addMesh(T, group, torus, ink, { scale: [0.25, 0.22, 0.5] });
        lens.position.copy(hit.point).addScaledVector(hit.normal, 0.06);
        lens.quaternion.setFromUnitVectors(forward, hit.normal);
      }
      const bridgeHit = surfaceHit(T, bodyMesh, 0, y);
      const bridge = addMesh(T, group, sphere, ink, { scale: [0.12, 0.03, 0.03] });
      bridge.position.copy(bridgeHit.point).addScaledVector(bridgeHit.normal, 0.06);
      bridge.quaternion.setFromUnitVectors(forward, bridgeHit.normal);
    }
  } else if (accessory === "headphones") {
    const width = layout.halfWidth + 0.02;
    const band = new T.TorusGeometry(width, 0.065, 10, 48, Math.PI);
    handle.extraGeometry.push(band);
    const frontZ = surfaceHit(T, bodyMesh, 0, 0.22).point.z + 0.03;
    addMesh(T, group, band, ink, { position: [0, 0.08, frontZ], rotation: [0, 0, 0] });
    addMesh(T, group, sphere, ink, { position: [-width - 0.04, -0.02, frontZ + 0.1], scale: [0.21, 0.28, 0.22] });
    addMesh(T, group, sphere, ink, { position: [width + 0.04, -0.02, frontZ + 0.1], scale: [0.21, 0.28, 0.22] });
    addMesh(T, group, sphere, accent, { position: [-width - 0.04, -0.02, frontZ + 0.27], scale: [0.1, 0.15, 0.05] });
    addMesh(T, group, sphere, accent, { position: [width + 0.04, -0.02, frontZ + 0.27], scale: [0.1, 0.15, 0.05] });
  } else if (accessory === "bow") {
    const lobe = (side: 1 | -1) => {
      const points: [number, number][] = [[0, 0], [side * 0.29, 0.17], [side * 0.29, -0.17]];
      const shape = new T.Shape();
      const radius = 0.07;
      for (let index = 0; index < 3; index += 1) {
        const [x, y] = points[index]!;
        const [px, py] = points[(index - 1 + 3) % 3]!;
        const [nx, ny] = points[(index + 1) % 3]!;
        const prevLength = Math.hypot(px - x, py - y) || 1;
        const nextLength = Math.hypot(nx - x, ny - y) || 1;
        const startX = x + ((px - x) / prevLength) * radius;
        const startY = y + ((py - y) / prevLength) * radius;
        const endX = x + ((nx - x) / nextLength) * radius;
        const endY = y + ((ny - y) / nextLength) * radius;
        if (index === 0) shape.moveTo(startX, startY);
        else shape.lineTo(startX, startY);
        shape.quadraticCurveTo(x, y, endX, endY);
      }
      shape.closePath();
      const geometry = new T.ExtrudeGeometry(shape, {
        depth: 0.12,
        bevelEnabled: true,
        bevelThickness: 0.035,
        bevelSize: 0.035,
        bevelSegments: 4
      });
      geometry.translate(0, 0, -0.06);
      handle.extraGeometry.push(geometry);
      addMesh(T, group, geometry, accent);
    };
    lobe(-1);
    lobe(1);
    addMesh(T, group, sphere, accent, { position: [0, 0, 0.03], scale: [0.07, 0.085, 0.07] });
    const bowHit = surfaceHit(T, bodyMesh, 0, layout.bowY);
    group.position.copy(bowHit.point).addScaledVector(bowHit.normal, 0.012);
    group.quaternion.setFromUnitVectors(forward, bowHit.normal);
    group.scale.setScalar(1.22);
  } else if (accessory === "beret") {
    addMesh(T, group, sphere, accent, { scale: [0.8, 0.24, 0.62] });
    addMesh(T, group, sphere, ink, { position: [0, 0.2, 0], scale: [0.06, 0.08, 0.06] });
    const top = surfaceTop(T, bodyMesh, 0.05, 0.1);
    group.position.copy(top.point).addScaledVector(top.normal, -0.05);
    group.quaternion.setFromUnitVectors(new T.Vector3(0, 1, 0), top.normal);
    group.rotateZ(-0.12);
  } else if (accessory === "flower") {
    for (let index = 0; index < 5; index += 1) {
      const angle = (index / 5) * Math.PI * 2;
      addMesh(T, group, sphere, accent, {
        position: [Math.cos(angle) * 0.16, Math.sin(angle) * 0.16, 0],
        scale: [0.15, 0.15, 0.07]
      });
    }
    addMesh(T, group, sphere, gold, { position: [0, 0, 0.07], scale: [0.1, 0.1, 0.06] });
    const top = surfaceTop(T, bodyMesh, 0.05, 0.1);
    group.position.copy(top.point).addScaledVector(top.normal, 0.12);
  } else if (accessory === "halo") {
    addMesh(T, group, torus, gold, { rotation: [Math.PI / 2, 0, 0], scale: [0.34, 0.34, 0.5] });
    const top = surfaceTop(T, bodyMesh);
    group.position.set(0, top.point.y + 0.38, 0);
  } else if (accessory === "leaf") {
    addMesh(T, group, sphere, leaf, { scale: [0.16, 0.26, 0.06], rotation: [0, 0, 0.45] });
    addMesh(T, group, sphere, leaf, { position: [0.02, 0.18, 0], scale: [0.07, 0.14, 0.04], rotation: [0, 0, 0.9] });
    const top = surfaceTop(T, bodyMesh, 0.05, 0.1);
    group.position.copy(top.point).addScaledVector(top.normal, 0.12);
  } else if (accessory === "scarf") {
    const scarfY = layout.bowY + 0.1;
    const { rx, rz } = surfaceProfile(T, bodyMesh, scarfY);
    addMesh(T, group, torus, accent, {
      position: [0, scarfY, 0],
      rotation: [Math.PI / 2, 0, 0],
      scale: [rx + 0.03, rz + 0.03, 0.6]
    });
    const tail = surfaceHit(T, bodyMesh, 0.16, scarfY - 0.04);
    const tailMesh = addMesh(T, group, sphere, accent, { scale: [0.13, 0.26, 0.05] });
    tailMesh.position.copy(tail.point).addScaledVector(tail.normal, 0.02);
    tailMesh.position.y -= 0.12;
    tailMesh.quaternion.setFromUnitVectors(forward, tail.normal);
    tailMesh.rotateZ(-0.1);
  } else if (accessory === "star") {
    const shape = new T.Shape();
    for (let index = 0; index < 10; index += 1) {
      const radius = index % 2 === 0 ? 0.5 : 0.21;
      const angle = -Math.PI / 2 + (index * Math.PI) / 5;
      const x = Math.cos(angle) * radius;
      const y = Math.sin(angle) * radius;
      if (index === 0) shape.moveTo(x, y);
      else shape.lineTo(x, y);
    }
    shape.closePath();
    const geometry = new T.ExtrudeGeometry(shape, { depth: 0.14, bevelEnabled: true, bevelSize: 0.025, bevelThickness: 0.025, bevelSegments: 2 });
    handle.extraGeometry.push(geometry);
    addMesh(T, group, geometry, gold, { scale: [0.42, 0.42, 0.42] });
    const top = surfaceTop(T, bodyMesh, 0.05, 0.1);
    group.position.copy(top.point).addScaledVector(top.normal, 0.18);
  }

  body.add(group);
  handle.accessoryGroup = group;
  void face;
}

export function buildPetScene(
  T: ThreeModule,
  options: { canvas: HTMLCanvasElement; pet: PetConfig; bodyColor: string; accentColor: string }
): PetSceneHandle {
  const { canvas, pet, bodyColor, accentColor } = options;
  const renderer = new T.WebGLRenderer({ canvas, alpha: true, antialias: true, powerPreference: "high-performance" });
  renderer.setClearColor(0x000000, 0);
  renderer.outputColorSpace = T.SRGBColorSpace;
  renderer.toneMapping = T.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.12;
  renderer.shadowMap.enabled = false;

  const scene = new T.Scene();
  const camera = new T.PerspectiveCamera(30, 1, 0.1, 30);
  camera.position.set(0, 0.08, 6.05);
  camera.lookAt(0, -0.02, 0);

  const environment = environmentTexture(T);
  scene.environment = environment;
  scene.environmentIntensity = 0.65;
  scene.add(new T.HemisphereLight(0xffffff, 0x9aa3b5, 1.7));
  const key = new T.DirectionalLight(0xfff7ec, 1.35);
  key.position.set(3, 5, 4);
  scene.add(key);
  const fill = new T.DirectionalLight(0xc6d8ff, 0.55);
  fill.position.set(-3, 1, 2);
  scene.add(fill);
  const rim = new T.DirectionalLight(0xffffff, 0.55);
  rim.position.set(0, 2, -4);
  scene.add(rim);

  const shadowCanvas = document.createElement("canvas");
  shadowCanvas.width = 128;
  shadowCanvas.height = 128;
  const shadowContext = shadowCanvas.getContext("2d");
  if (shadowContext) {
    const gradient = shadowContext.createRadialGradient(64, 64, 4, 64, 64, 62);
    gradient.addColorStop(0, "rgb(0 0 0 / 0.62)");
    gradient.addColorStop(0.55, "rgb(0 0 0 / 0.28)");
    gradient.addColorStop(1, "rgb(0 0 0 / 0)");
    shadowContext.fillStyle = gradient;
    shadowContext.fillRect(0, 0, 128, 128);
  }
  const shadowTexture = new T.CanvasTexture(shadowCanvas);
  const shadowMaterial = new T.MeshBasicMaterial({
    map: shadowTexture,
    transparent: true,
    opacity: 0.45,
    depthWrite: false,
    toneMapped: false
  });
  const shadow = new T.Mesh(new T.PlaneGeometry(2.6, 2.6), shadowMaterial);
  shadow.rotation.x = -Math.PI / 2;
  shadow.position.y = -1.03;
  shadow.renderOrder = -1;
  scene.add(shadow);

  const bodyColorValue = colorize(T, bodyColor, 0.18, pet.vivid);
  const accentValue = new T.Color(accentColor);
  const bodyMaterial = new T.MeshPhysicalMaterial({
    color: bodyColorValue,
    roughness: pet.vivid ? 0.92 : pet.finish === "glossy" ? 0.2 : pet.finish === "velvet" ? 0.72 : 0.98,
    metalness: 0,
    clearcoat: pet.vivid ? 0 : pet.finish === "glossy" ? 1 : pet.finish === "velvet" ? 0.18 : 0,
    clearcoatRoughness: pet.finish === "glossy" ? 0.16 : 0.8,
    sheen: pet.vivid ? 0 : pet.finish === "fur" ? 1 : pet.finish === "velvet" ? 0.65 : 0,
    sheenRoughness: 0.82,
    sheenColor: new T.Color("#ffffff"),
    envMapIntensity: pet.vivid ? 0 : pet.finish === "glossy" ? 0.8 : 0.35,
    specularIntensity: pet.vivid ? 0 : 1
  });
  const accentMaterial = new T.MeshStandardMaterial({ color: accentValue, roughness: 0.48, metalness: 0.05 });
  const eyeDark = new T.MeshStandardMaterial({ color: 0x221e24, roughness: 0.16 });
  eyeDark.name = "eye-dark";
  const eyeWhite = new T.MeshStandardMaterial({ color: 0xffffff, roughness: 0.12 });
  eyeWhite.name = "eye-white";

  const materials: THREE.Material[] = [bodyMaterial, accentMaterial, eyeDark, eyeWhite];
  const textures: THREE.Texture[] = [environment, shadowTexture];
  if (pet.finish !== "glossy") {
    const fur = furTexture(T, pet.furDensity);
    if (!pet.vivid) bodyMaterial.map = fur.color;
    bodyMaterial.normalMap = fur.normal;
    bodyMaterial.normalScale = new T.Vector2(
      pet.furDensity === "soft" ? 0.8 : pet.furDensity === "shaggy" ? 1.7 : 1.25,
      pet.furDensity === "soft" ? 0.8 : pet.furDensity === "shaggy" ? 1.7 : 1.25
    );
    // The fur textures are cached and shared across rebuilds, so they stay
    // alive for the app session instead of being disposed with this handle.
  }
  const extraGeometry: THREE.BufferGeometry[] = [];
  const sphere = new T.SphereGeometry(1, 48, 32);
  const torus = new T.TorusGeometry(1, 0.14, 12, 44);
  const arc = new T.TorusGeometry(0.19, 0.035, 8, 22, Math.PI);
  const heart = heartEyeGeometry(T);
  extraGeometry.push(sphere, torus, arc, heart);

  const root = new T.Group();
  const bodyGroup = new T.Group();
  root.add(bodyGroup);
  scene.add(root);

  const { geometry, scale } = bodyGeometry(T, pet.shape);
  extraGeometry.push(geometry);
  const bodyMesh = addMesh(T, bodyGroup, geometry, bodyMaterial, { scale });
  bodyMesh.castShadow = true;
  bodyMesh.updateMatrixWorld(true);

  const handle: PetSceneHandle = {
    renderer, scene, camera, root, body: bodyGroup, face: new T.Group(),
    eyePivots: [], accessoryGroup: null, shadow, shadowMaterial, shape: pet.shape, layout: LAYOUTS[pet.shape],
    bigEyes: pet.shape === "frog", heart, extraGeometry, materials, textures,
    dispose: () => {
      for (const item of extraGeometry) item.dispose();
      for (const material of materials) material.dispose();
      for (const texture of textures) texture.dispose();
      renderer.dispose();
    }
  };



  if (pet.shape === "frog") {
    for (const side of [-1, 1] as const) {
      addMesh(T, bodyGroup, sphere, bodyMaterial, { position: [side * 0.55, 0.68, 0.42], scale: [0.34, 0.34, 0.34] });
    }
  }
  if (pet.shape === "dog") {
    const dogEar = roundedShapeGeometry(T, [[0, 0.55], [0.33, 0.4], [0.38, 0.05], [0.24, -0.34], [0, -0.55], [-0.24, -0.34], [-0.38, 0.05], [-0.33, 0.4]], 0.2);
    extraGeometry.push(dogEar);
    for (const side of [-1, 1] as const) {
      addMesh(T, bodyGroup, dogEar, bodyMaterial, {
        position: [side * 0.82, -0.08, 0.02],
        scale: [0.74, 1, 0.46],
        rotation: [0, 0, side * 0.2]
      });
    }
  }
  if (pet.shape === "cat") {
    const catEar = roundedShapeGeometry(T, [[0, 0.52], [-0.42, -0.2], [0.42, -0.2]], 0.17);
    extraGeometry.push(catEar);
    for (const side of [-1, 1] as const) {
      addMesh(T, bodyGroup, catEar, bodyMaterial, {
        position: [side * 0.52, 0.8, 0.02],
        scale: [0.86, 0.8, 0.5],
        rotation: [0, 0, -side * 0.28]
      });
    }
  }

  const face = handle.face;
  bodyGroup.add(face);
  const forward = new T.Vector3(0, 0, 1);
  for (const side of [-1, 1] as const) {
    const pivot = new T.Group();
    const layout = handle.layout;
    if (handle.bigEyes) {
      pivot.position.set(side * layout.eyeX, layout.eyeY, 0.78);
    } else {
      const hit = surfaceHit(T, bodyMesh, side * layout.eyeX, layout.eyeY);
      pivot.position.copy(hit.point).addScaledVector(hit.normal, 0.004);
      pivot.quaternion.setFromUnitVectors(forward, hit.normal);
    }
    face.add(pivot);
    handle.eyePivots.push(pivot);
  }
  addEyes(T, handle, pet.face);
  if (pet.shape === "frog") {
    const smile = new T.TorusGeometry(0.16, 0.025, 8, 24, Math.PI);
    extraGeometry.push(smile);
    const mouth = new T.Mesh(smile, eyeDark);
    mouth.position.set(0, -0.22, 0.94);
    mouth.rotation.z = Math.PI;
    face.add(mouth);
  }

  addAccessory(T, handle, bodyMesh, pet.accessory, accentMaterial);

  return handle;
}

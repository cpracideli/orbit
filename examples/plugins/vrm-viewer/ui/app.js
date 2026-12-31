"use strict";

// A model is held in memory only, and larger files would stall the page.
const MAX_MODEL_BYTES = 100 * 1024 * 1024;
const PLACEHOLDER = "A placeholder figure. Open a .vrm file of your own to see it here.";

const canvas = document.getElementById("canvas");
const stage = document.getElementById("stage");
const status = document.getElementById("status");
const toggle = document.getElementById("toggle");
const remove = document.getElementById("remove");
const picker = document.getElementById("file");
const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");

let renderer = null;
let scene;
let camera;
let last;
let figure;
let vrm = null;
let bounds;
let playing = !reduced.matches;
let time = 0;
let request = 0;
let latest = 0; // Only the last file chosen is shown.

function start() {
  renderer = new VRMKit.WebGLRenderer({ canvas, antialias: true, alpha: true });
  renderer.outputColorSpace = VRMKit.SRGBColorSpace;
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  scene = new VRMKit.Scene();
  camera = new VRMKit.PerspectiveCamera(25, 1, 0.01, 100);
  const sun = new VRMKit.DirectionalLight(0xffffff, 1.8);
  sun.position.set(1, 2, 3);
  scene.add(sun, new VRMKit.AmbientLight(0xffffff, 1.2));
  show(window.placeholderFigure(), null);
  new ResizeObserver(frame).observe(stage);
}

// Keeps the whole figure inside the stage, whatever its shape.
function frame() {
  const { clientWidth: width, clientHeight: height } = stage;
  if (!width || !height) return;
  renderer.setSize(width, height, false);
  camera.aspect = width / height;
  const size = bounds.getSize(new VRMKit.Vector3());
  const center = bounds.getCenter(new VRMKit.Vector3());
  const half = Math.tan((camera.fov * Math.PI) / 360);
  const distance = (Math.max(size.y, size.x / camera.aspect) * 1.15) / (2 * half) + size.z / 2;
  camera.position.set(center.x, center.y, center.z + distance);
  camera.near = distance / 100;
  camera.far = distance * 10;
  camera.lookAt(center);
  camera.updateProjectionMatrix();
  renderer.render(scene, camera);
}

// Arms down from the T-pose, slow breathing and a blink every few seconds.
function animate(delta) {
  time += delta;
  if (!vrm) {
    figure.rotation.y = Math.sin(time * 0.6) * 0.35;
    figure.position.y = Math.sin(time * 1.8) * 0.015;
    return;
  }
  const bone = (name) => vrm.humanoid.getNormalizedBoneNode(name);
  // VRM 0.x models face the other way, so their rotations are mirrored.
  const side = vrm.meta.metaVersion === "0" ? -1 : 1;
  const breath = Math.sin(time * 1.8) * 0.02;
  const left = bone("leftUpperArm");
  const right = bone("rightUpperArm");
  const chest = bone("chest") ?? bone("spine");
  if (left) left.rotation.z = -side * (1.25 + breath);
  if (right) right.rotation.z = side * (1.25 + breath);
  if (chest) chest.rotation.x = breath;
  vrm.expressionManager?.setValue("blink", time % 4 > 3.85 ? 1 : 0);
  vrm.update(delta);
}

function show(object, model) {
  if (figure) {
    scene.remove(figure);
    VRMKit.VRMUtils.deepDispose(figure);
  }
  figure = object;
  vrm = model;
  time = 0;
  scene.add(figure);
  animate(0);
  figure.updateMatrixWorld(true);
  bounds = new VRMKit.Box3().setFromObject(figure, true);
  vrm?.springBoneManager?.reset();
  remove.hidden = !vrm;
  canvas.setAttribute("aria-label", vrm ? "Your VRM model" : "A placeholder figure");
  frame();
}

function tick(now) {
  // A long gap, such as after being hidden, must not throw the hair around.
  animate(Math.min(Math.max(now - last, 0) / 1000, 0.1));
  last = now;
  renderer.render(scene, camera);
  request = requestAnimationFrame(tick);
}

// Nothing is scheduled while paused or hidden.
function update() {
  cancelAnimationFrame(request);
  toggle.textContent = playing ? "Pause" : "Play";
  if (renderer && playing && !document.hidden) {
    last = performance.now();
    request = requestAnimationFrame(tick);
  }
}

async function open(file) {
  const current = ++latest;
  status.textContent = `Opening ${file.name}…`;
  try {
    if (file.size > MAX_MODEL_BYTES) throw new Error("The file is larger than 100 MB.");
    const loader = new VRMKit.GLTFLoader();
    loader.register(window.embeddedTextures);
    loader.register((parser) => new VRMKit.VRMLoaderPlugin(parser));
    const bytes = await file.arrayBuffer();
    // A .vrm file is a binary glTF file.
    if (new TextDecoder().decode(bytes.slice(0, 4)) !== "glTF") {
      throw new Error("This is not a VRM model.");
    }
    const gltf = await loader.parseAsync(bytes, "");
    const model = gltf.userData.vrm;
    if (!model) {
      VRMKit.VRMUtils.deepDispose(gltf.scene);
      throw new Error("This is not a VRM model.");
    }
    if (current !== latest) return VRMKit.VRMUtils.deepDispose(model.scene);
    VRMKit.VRMUtils.rotateVRM0(model);
    // Animated meshes move away from the bounds three.js culls them by.
    model.scene.traverse((node) => (node.frustumCulled = false));
    show(model.scene, model);
    status.textContent = `${model.meta.name || model.meta.title || file.name}. It stays on this computer.`;
  } catch (error) {
    if (current === latest) status.textContent = `Could not open ${file.name}: ${error.message}`;
  }
}

document.getElementById("open").addEventListener("click", () => picker.click());
picker.addEventListener("change", () => {
  const [file] = picker.files;
  picker.value = ""; // The same file can be chosen again.
  if (file) open(file);
});
remove.addEventListener("click", () => {
  latest++;
  show(window.placeholderFigure(), null);
  status.textContent = PLACEHOLDER;
});
toggle.addEventListener("click", () => {
  playing = !playing;
  update();
});
reduced.addEventListener("change", () => {
  playing = !reduced.matches;
  update();
});
document.addEventListener("visibilitychange", update);

try {
  start();
  update();
} catch {
  status.textContent = "This WebView cannot draw 3D graphics (WebGL is not available).";
  for (const button of document.querySelectorAll("button")) button.disabled = true;
}

window.orbit?.theme.current().then((theme) => {
  const root = document.documentElement;
  for (const name of ["background", "surface", "text", "accent"]) {
    root.style.setProperty(`--${name}`, theme[name]);
  }
});

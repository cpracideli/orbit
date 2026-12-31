"use strict";

const player = lottiePlayer(window.ORBI, document.getElementById("stage"));
const segments = new Map(window.ORBI.markers.map((m) => [m.cm, m]));
const toggle = document.getElementById("toggle");
const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");

let segment = segments.get("idle");
let playing = !reduced.matches;
let elapsed = 0;
let last = null;
let request = 0;

function tick(now) {
  if (last !== null) elapsed += ((now - last) / 1000) * window.ORBI.fr;
  last = now;
  if (segment.cm !== "idle" && elapsed >= segment.dr) {
    segment = segments.get("idle");
    elapsed = 0;
  }
  player.draw(segment.tm + (elapsed % segment.dr));
  request = requestAnimationFrame(tick);
}

// Nothing is scheduled while paused or hidden.
function update() {
  cancelAnimationFrame(request);
  last = null;
  toggle.textContent = playing ? "Pause" : "Play";
  if (playing && !document.hidden) request = requestAnimationFrame(tick);
}

toggle.addEventListener("click", () => {
  playing = !playing;
  update();
});
document.getElementById("celebrate").addEventListener("click", () => {
  segment = segments.get("celebrate");
  elapsed = 0;
  playing = true;
  update();
});
reduced.addEventListener("change", () => {
  playing = !reduced.matches;
  update();
});
document.addEventListener("visibilitychange", update);

player.draw(0);
update();

window.orbit?.theme.current().then((theme) => {
  const root = document.documentElement;
  for (const name of ["background", "surface", "text", "accent"]) {
    root.style.setProperty(`--${name}`, theme[name]);
  }
});

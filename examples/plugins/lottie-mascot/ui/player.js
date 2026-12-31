// A small renderer for the part of Lottie that mascot.js uses: shape layers with
// parents, groups, ellipses, rectangles, paths, solid fills and strokes, and
// keyframed transforms (linear, bezier-eased or held). Anything else is ignored.
"use strict";

function lottiePlayer(data, host) {
  const make = (name, parent, attributes) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", name);
    for (const key in attributes) node.setAttribute(key, attributes[key]);
    parent.appendChild(node);
    return node;
  };
  // y for x on the cubic bezier from (0,0) to (1,1) with handles a and b.
  const ease = (x, a, b) => {
    const at = (t, p, q) => 3 * p * t * (1 - t) ** 2 + 3 * q * t * t * (1 - t) + t ** 3;
    let low = 0;
    let high = 1;
    for (let i = 0; i < 20; i++) {
      const mid = (low + high) / 2;
      if (at(mid, a.x[0], b.x[0]) < x) low = mid;
      else high = mid;
    }
    return at(low, a.y[0], b.y[0]);
  };
  const value = (property, frame) => {
    if (!property.a) return property.k;
    const keys = property.k;
    let i = 0;
    while (i < keys.length - 1 && frame >= keys[i + 1].t) i++;
    const from = keys[i];
    const to = keys[i + 1];
    if (!to || from.h || frame <= from.t) return from.s;
    const part = ease((frame - from.t) / (to.t - from.t), from.o, from.i);
    return from.s.map((v, n) => v + (to.s[n] - v) * part);
  };
  const first = (v) => (Array.isArray(v) ? v[0] : v);
  const matrix = (ks, frame) => {
    const p = value(ks.p, frame);
    const a = value(ks.a, frame);
    const s = value(ks.s, frame);
    const r = first(value(ks.r, frame));
    return `translate(${p[0]} ${p[1]}) rotate(${r}) scale(${s[0] / 100} ${s[1] / 100}) translate(${-a[0]} ${-a[1]})`;
  };
  const color = (c) => `rgb(${c.slice(0, 3).map((v) => Math.round(v * 255)).join(",")})`;
  const outline = ({ v, i, o, c }) => {
    const curve = (from, to) =>
      `C${v[from][0] + o[from][0]} ${v[from][1] + o[from][1]} ` +
      `${v[to][0] + i[to][0]} ${v[to][1] + i[to][1]} ${v[to][0]} ${v[to][1]}`;
    let d = `M${v[0][0]} ${v[0][1]}`;
    for (let n = 1; n < v.length; n++) d += curve(n - 1, n);
    return c ? `${d}${curve(v.length - 1, 0)}Z` : d;
  };

  const svg = make("svg", host, { viewBox: `0 0 ${data.w} ${data.h}`, "aria-hidden": "true" });
  const updates = [];

  // Lottie lists the topmost item first; SVG paints the last one on top.
  function group(items, parent) {
    const paint = { fill: "none", stroke: "none" };
    for (const item of items) {
      if (item.ty === "fl") {
        paint.fill = color(item.c.k);
        paint["fill-opacity"] = item.o.k / 100;
      } else if (item.ty === "st") {
        paint.stroke = color(item.c.k);
        paint["stroke-opacity"] = item.o.k / 100;
        paint["stroke-width"] = item.w.k;
        paint["stroke-linecap"] = "round";
        paint["stroke-linejoin"] = "round";
      }
    }
    for (const item of [...items].reverse()) {
      if (item.ty === "gr") {
        const node = make("g", parent);
        const transform = item.it.find((child) => child.ty === "tr");
        updates.push((frame) => {
          node.setAttribute("transform", matrix(transform, frame));
          node.setAttribute("opacity", first(value(transform.o, frame)) / 100);
        });
        group(item.it, node);
      } else if (item.ty === "el") {
        const [x, y] = item.p.k;
        const [w, h] = item.s.k;
        make("ellipse", parent, { ...paint, cx: x, cy: y, rx: w / 2, ry: h / 2 });
      } else if (item.ty === "rc") {
        const [x, y] = item.p.k;
        const [w, h] = item.s.k;
        make("rect", parent, { ...paint, x: x - w / 2, y: y - h / 2, width: w, height: h, rx: item.r.k });
      } else if (item.ty === "sh") {
        make("path", parent, { ...paint, d: outline(item.ks.k) });
      }
    }
  }

  const layers = new Map(data.layers.map((layer) => [layer.ind, layer]));
  for (const layer of [...data.layers].reverse()) {
    // A parent passes on its transform, never its opacity.
    const chain = [layer];
    // A missing parent or a cycle ends the chain.
    for (let p = layers.get(layer.parent); p && !chain.includes(p); p = layers.get(p.parent)) chain.unshift(p);
    const node = make("g", svg);
    updates.push((frame) => {
      node.setAttribute("transform", chain.map((l) => matrix(l.ks, frame)).join(" "));
      node.setAttribute("opacity", first(value(layer.ks.o, frame)) / 100);
    });
    group(layer.shapes, node);
  }

  return { draw: (frame) => updates.forEach((update) => update(frame)) };
}

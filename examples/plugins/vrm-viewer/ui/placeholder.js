"use strict";

// Shown until you open a model: a figure made of primitives, so that no model ships with Orbit.
window.placeholderFigure = () => {
  const { CapsuleGeometry, Group, Mesh, MeshStandardMaterial, SphereGeometry, TorusGeometry } = VRMKit;
  const paint = (color) => new MeshStandardMaterial({ color, roughness: 0.6 });
  const body = paint(0x8b7cf6);
  const skin = paint(0xecebf5);
  const dark = paint(0x22202e);
  const figure = new Group();
  const add = (geometry, material, x, y, z = 0) => {
    const mesh = new Mesh(geometry, material);
    mesh.position.set(x, y, z);
    figure.add(mesh);
    return mesh;
  };
  add(new CapsuleGeometry(0.2, 0.3, 8, 24), body, 0, 0.66);
  add(new SphereGeometry(0.27, 32, 24), skin, 0, 1.25);
  for (const side of [-1, 1]) {
    add(new SphereGeometry(0.035, 16, 12), dark, side * 0.095, 1.27, 0.25);
    add(new CapsuleGeometry(0.06, 0.28, 6, 16), body, side * 0.29, 0.68).rotation.z = side * 0.3;
    add(new CapsuleGeometry(0.075, 0.2, 6, 16), dark, side * 0.11, 0.18);
  }
  add(new TorusGeometry(0.36, 0.014, 12, 64), body, 0, 1.25).rotation.x = 1.9;
  return figure;
};

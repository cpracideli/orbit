"use strict";

// three.js reads the images inside a model through `blob:` addresses, which the
// page policy of plugin tabs does not allow. This decodes the same bytes without
// any address: nothing is fetched, and the policy stays as it is.
window.embeddedTextures = (parser) => ({
  name: "ORBIT_embedded_textures",
  // A texture that names its image only in an extension is WebP, AVIF or KTX2. three.js
  // takes some of those before loadTexture below is asked, so they are refused up front.
  async beforeRoot() {
    const textures = parser.json.textures ?? [];
    if (textures.some((texture) => texture.source === undefined && texture.extensions)) {
      throw new Error("The model uses an unsupported texture format.");
    }
  },
  async loadTexture(index) {
    const { json } = parser;
    const texture = json.textures[index];
    const image = json.images?.[texture.source];
    if (image?.bufferView === undefined) {
      throw new Error("The model refers to an image outside the file.");
    }
    const bytes = await parser.getDependency("bufferView", image.bufferView);
    const bitmap = await createImageBitmap(new Blob([bytes], { type: image.mimeType }), {
      premultiplyAlpha: "none",
      colorSpaceConversion: "none",
    });
    const wraps = {
      33071: VRMKit.ClampToEdgeWrapping,
      33648: VRMKit.MirroredRepeatWrapping,
      10497: VRMKit.RepeatWrapping,
    };
    const filters = {
      9728: VRMKit.NearestFilter,
      9729: VRMKit.LinearFilter,
      9984: VRMKit.NearestMipmapNearestFilter,
      9985: VRMKit.LinearMipmapNearestFilter,
      9986: VRMKit.NearestMipmapLinearFilter,
      9987: VRMKit.LinearMipmapLinearFilter,
    };
    const sampler = json.samplers?.[texture.sampler] ?? {};
    const result = new VRMKit.Texture(bitmap);
    result.flipY = false;
    result.wrapS = wraps[sampler.wrapS] ?? VRMKit.RepeatWrapping;
    result.wrapT = wraps[sampler.wrapT] ?? VRMKit.RepeatWrapping;
    result.magFilter = filters[sampler.magFilter] ?? VRMKit.LinearFilter;
    result.minFilter = filters[sampler.minFilter] ?? VRMKit.LinearMipmapLinearFilter;
    result.needsUpdate = true;
    parser.associations.set(result, { textures: index });
    return result;
  },
});

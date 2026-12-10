import { mountPlate } from "./living-plate.ts";

const root = document.querySelector<HTMLElement>("[data-plate]");
if (root !== null) {
  const controller = new AbortController();
  mountPlate(root, controller.signal, {
    cleanAvif: "./assets/clean.avif",
    cleanWebp: "./assets/clean.webp",
    data: "./assets/data.webp",
  });
  window.addEventListener("beforeunload", () => controller.abort(), { once: true });

  // Deterministic QA readiness hook compatible with Playwright multi-viewport contrast capture.
  const images = Array.from(root.querySelectorAll("img"));
  const waitLoaded = Promise.all(
    images.map(
      (img) =>
        new Promise<void>((resolve) => {
          if (img.complete && img.naturalWidth > 0) {
            resolve();
            return;
          }
          img.addEventListener("load", () => resolve(), { once: true });
          img.addEventListener("error", () => resolve(), { once: true });
        }),
    ),
  );
  Promise.all([waitLoaded, document.fonts.ready]).then(() => {
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        document.body.id = "screenshot-ready";
      });
    });
  });
}

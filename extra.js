// Make the theme-aware <picture> images from the README follow the pkgdown
// light switch on the home page. Article diagrams use extra.scss instead.
//
// The light switch sets `data-bs-theme` on <html>, but a <picture> only reacts
// to the OS `prefers-color-scheme` media query, so toggling the site theme does
// not swap the logo or the pipeline diagram on its own. We read the light and dark
// sources from each <picture>, drop the <source> so the <img> is fully under our
// control, then point each <img> at the variant that matches the active theme
// (and keep it in sync when the switch changes).
(function () {
  function collect() {
    document.querySelectorAll("picture").forEach(function (pic) {
      var img = pic.querySelector("img");
      var source = pic.querySelector('source[media*="prefers-color-scheme"]');
      if (!img || !source || img.dataset.themeLight) return;
      img.dataset.themeLight = img.getAttribute("src");
      img.dataset.themeDark = source.getAttribute("srcset");
      source.parentNode.removeChild(source);
    });
  }
  // Articles and reference pages show the logo as a plain image.
  function collectLogo() {
    document.querySelectorAll("img.logo").forEach(function (img) {
      if (img.dataset.themeLight) return;
      var src = img.getAttribute("src");
      if (!/(^|\/)logo\.svg$/.test(src)) return;
      img.dataset.themeLight = src;
      img.dataset.themeDark = src.replace(/logo\.svg$/, "reference/figures/logo-dark.svg");
    });
  }
  function apply() {
    var dark = document.documentElement.getAttribute("data-bs-theme") === "dark";
    document.querySelectorAll("img[data-theme-light]").forEach(function (img) {
      var want = dark ? img.dataset.themeDark : img.dataset.themeLight;
      if (img.getAttribute("src") !== want) img.setAttribute("src", want);
    });
  }
  function init() {
    collect();
    collectLogo();
    apply();
    new MutationObserver(apply).observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-bs-theme"],
    });
  }
  if (document.readyState !== "loading") init();
  else document.addEventListener("DOMContentLoaded", init);
})();

// Some pictures move once. Start each of them when it comes into view.
document.addEventListener("DOMContentLoaded", () => {
  if (!("IntersectionObserver" in window) || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const seen = new IntersectionObserver((entries) => entries.forEach(({ isIntersecting, target }) => {
    if (!isIntersecting) return;
    seen.unobserve(target);
    target.src = target.src + "?play";
  }), { threshold: 0.6 });
  ["pipeline-overview", "two-computers", "first-export", "config-overview", "app-startup-steps"].forEach((name) =>
    document.querySelectorAll(`figure img[src*="/${name}"]`).forEach((img) => seen.observe(img)));
});

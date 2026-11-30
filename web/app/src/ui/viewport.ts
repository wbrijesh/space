// iOS doesn't shrink the page for the keyboard (and `interactive-widget` isn't there yet), so
// the app follows the visual viewport itself: it's laid out in what the keyboard leaves, and
// the composer stays just above it. `html.keyboard` is set while it's up (no bottom safe area).
//
// Only while the keyboard is up does the app follow where the visual viewport is: iOS 26 can
// leave `offsetTop` off zero after the keyboard goes, and the page can be moved under the app by
// a swipe, and either would carry the app off the top of the screen. With no keyboard the app
// is at the top, and a page that moved is put back.

export function followViewport() {
  const vv = window.visualViewport;
  const root = document.documentElement;
  if (!vv) return;
  const update = () => {
    const keyboard = window.innerHeight - vv.height > 120;
    root.style.setProperty("--vv-height", `${vv.height}px`);
    root.style.setProperty("--vv-top", `${keyboard ? vv.offsetTop : 0}px`);
    root.classList.toggle("keyboard", keyboard);
    if (!keyboard && (window.scrollX !== 0 || window.scrollY !== 0)) window.scrollTo(0, 0);
  };
  vv.addEventListener("resize", update);
  vv.addEventListener("scroll", update);
  window.addEventListener("scroll", update);
  update();
}

// iOS doesn't shrink the page for the keyboard (and `interactive-widget` isn't there yet), so
// the app follows the visual viewport itself: it's laid out in what the keyboard leaves, and
// the composer stays just above it. `html.keyboard` is set while it's up (no bottom safe area).

export function followViewport() {
  const vv = window.visualViewport;
  const root = document.documentElement;
  if (!vv) return;
  const update = () => {
    root.style.setProperty("--vv-height", `${vv.height}px`);
    root.style.setProperty("--vv-top", `${vv.offsetTop}px`);
    root.classList.toggle("keyboard", window.innerHeight - vv.height > 120);
  };
  vv.addEventListener("resize", update);
  vv.addEventListener("scroll", update);
  update();
}

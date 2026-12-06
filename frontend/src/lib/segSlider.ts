/**
 * Gives every `.seg` segmented control a sliding active pill. The pill is the
 * container's ::before, positioned from CSS variables this module keeps in
 * sync with the pressed/selected button. Pages keep using plain `.seg` markup.
 */
const ACTIVE = 'button[aria-pressed="true"], button[aria-selected="true"], a[aria-current="page"]';

const sized = new WeakSet<HTMLElement>();
const resize = typeof ResizeObserver !== "undefined" ? new ResizeObserver((entries) => entries.forEach((e) => place(e.target as HTMLElement))) : null;

function place(seg: HTMLElement) {
  const active = seg.querySelector<HTMLElement>(`:scope > ${ACTIVE.split(", ").join(", :scope > ")}`);
  if (!active) {
    seg.removeAttribute("data-slide");
    return;
  }
  seg.style.setProperty("--seg-x", `${active.offsetLeft}px`);
  seg.style.setProperty("--seg-y", `${active.offsetTop}px`);
  seg.style.setProperty("--seg-w", `${active.offsetWidth}px`);
  seg.style.setProperty("--seg-h", `${active.offsetHeight}px`);
  if (!seg.hasAttribute("data-slide")) {
    // First placement: appear without sliding in from 0.
    seg.setAttribute("data-slide", "init");
    requestAnimationFrame(() => seg.setAttribute("data-slide", ""));
  }
}

function scan(root: ParentNode) {
  root.querySelectorAll<HTMLElement>(".seg").forEach((seg) => {
    if (!sized.has(seg)) {
      sized.add(seg);
      resize?.observe(seg);
    }
    place(seg);
  });
}

export function installSegSlider() {
  if (typeof document === "undefined" || typeof MutationObserver === "undefined") return;
  let queued = false;
  const flush = () => {
    queued = false;
    scan(document);
  };
  new MutationObserver(() => {
    if (!queued) {
      queued = true;
      requestAnimationFrame(flush);
    }
  }).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["aria-pressed", "aria-selected", "aria-current"] });
  scan(document);
}

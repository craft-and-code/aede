const track = document.querySelector(".terminal-examples");
const markers = document.querySelector(".terminal-markers");
const status = document.querySelector(".terminal-status");
const indicator = markers.querySelector(".terminal-marker-indicator");
const blob = indicator.firstElementChild;
const motion = matchMedia("(prefers-reduced-motion: no-preference)");
const slides = Array.from(track.children);

let markerIndex;
let deformation;
function moveMarker(index) {
  if (index === markerIndex) return;
  indicator.style.setProperty("--marker-position", `${100 * (index + .5) / slides.length}%`);
  if (markerIndex !== undefined && motion.matches) {
    const direction = Math.sign(index - markerIndex);
    deformation?.cancel();
    deformation = blob.animate([
      { transform: "none", offset: 0 },
      { transform: `translateX(${direction * 3}px) scale(1.75, .76)`, offset: .32 },
      { transform: `translateX(${-direction}px) scale(.91, 1.12)`, offset: .8 },
      { transform: "none", offset: 1 },
    ], { duration: 440, easing: "ease-in-out" });
  }
  markerIndex = index;
}

motion.addEventListener("change", () => deformation?.cancel());

const buttons = slides.map((slide, index) => {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("aria-label", slide.getAttribute("aria-label"));
  button.setAttribute("aria-controls", slide.id);
  button.addEventListener("click", () => {
    moveMarker(index);
    track.scrollTo({ left: slide.offsetLeft });
  });
  return button;
});

function showCurrent(index) {
  buttons.forEach((button, position) => {
    if (position === index) button.setAttribute("aria-current", "true");
    else button.removeAttribute("aria-current");
  });
}

let settled = 0;
function syncAfterScroll() {
  const distance = (slide) => Math.abs(slide.offsetLeft - track.scrollLeft);
  const closest = slides.reduce((nearest, slide) => distance(slide) < distance(nearest) ? slide : nearest);
  const index = slides.indexOf(closest);
  moveMarker(index);
  if (index === settled) return;
  settled = index;
  showCurrent(index);
  status.textContent = closest.getAttribute("aria-label");
}

if ("onscrollend" in track) {
  track.addEventListener("scrollend", syncAfterScroll);
} else {
  let settleTimer;
  track.addEventListener("scroll", () => {
    clearTimeout(settleTimer);
    settleTimer = setTimeout(syncAfterScroll, 160);
  }, { passive: true });
}

moveMarker(settled);
showCurrent(settled);
indicator.before(...buttons);
markers.hidden = false;

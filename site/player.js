const $ = selector => document.querySelector(selector);
const $$ = selector => [...document.querySelectorAll(selector)];
const reduced = matchMedia("(prefers-reduced-motion: reduce)");

function menu(open) {
  $("#menu").setAttribute("aria-expanded", open);
  $("#nav").classList.toggle("open", open);
}
$("#menu").onclick = () => {
  const open = !$("#nav").classList.contains("open");
  menu(open);
  if (open) $("#nav a").focus();
};
document.addEventListener("click", event => {
  if (!event.target.closest("#menu")) menu(false);
});
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && $("#nav").classList.contains("open")) {
    menu(false);
    $("#menu").focus();
  }
});

const audio = $("audio");
const seek = $(".timeline input");
const volume = $(".volume input");
let paused = reduced.matches || !!navigator.connection?.saveData;
document.documentElement.classList.toggle("paused", paused);
reduced.addEventListener("change", () => {
  paused = reduced.matches || !!navigator.connection?.saveData;
  document.documentElement.classList.toggle("paused", paused);
});
// Relative loudness of Daybreak in 108 equal slices.
const levels = [
  12,13,11,16,19,14,20,19,17,24,24,24,28,28,27,31,31,29,28,29,32,29,31,35,30,34,27,
  31,31,35,32,33,38,36,24,33,34,31,36,38,32,36,34,38,38,39,34,33,36,36,33,39,35,34,
  37,38,35,22,16,15,16,17,13,10,18,23,20,23,19,23,34,34,27,33,33,31,33,34,38,36,35,
  29,36,38,37,42,40,36,39,40,40,40,31,27,23,20,24,23,16,16,17,14,12,9,5,5,5,5,
];
const wave = $(".wave");
const bars = levels.map(height => {
  const bar = wave.appendChild(document.createElement("i"));
  bar.style.height = height + "px";
  return bar;
});
const clock = seconds => Math.floor(seconds / 60) + ":" + String(Math.floor(seconds % 60)).padStart(2, "0");
function progress(time) {
  seek.value = time;
  $("#time").textContent = clock(time);
  bars.forEach((bar,i) => bar.classList.toggle("heard", i < time / seek.max * bars.length));
}
function play() {
  audio.play().catch(error => {
    if (error.name !== "AbortError") $("#song").textContent = "Unavailable";
  });
}
function toggle(button, label, icon) {
  button.setAttribute("aria-label", label);
  button.querySelector("use").setAttribute("href", "#i-" + icon);
}
function transport() {
  if (!audio.paused) $("#song").textContent = "Daybreak";
  $(".hero").classList.toggle("playing", !audio.paused);
  toggle($("#play"), audio.paused ? "Play Daybreak" : "Pause Daybreak", audio.paused ? "play" : "pause");
}
$("#play").onclick = () => audio.paused ? play() : audio.pause();
audio.onplay = audio.onpause = transport;
audio.ontimeupdate = () => progress(audio.currentTime);
audio.onloadedmetadata = () => {
  if (!Number.isFinite(audio.duration)) return;
  seek.max = audio.duration;
  $("#duration").textContent = clock(audio.duration);
};
seek.oninput = () => audio.currentTime = Number(seek.value);
audio.volume = volume.value / 100;
volume.oninput = () => {
  audio.volume = volume.value / 100;
  audio.muted = !audio.volume;
};
$("#mute").onclick = () => {
  if (!audio.volume) audio.volume = .65;
  audio.muted = !audio.muted;
};
audio.onvolumechange = () => {
  volume.value = audio.muted ? 0 : audio.volume * 100;
  volume.style.setProperty("--level", volume.value + "%");
  toggle($("#mute"),audio.muted ? "Unmute" : "Mute",audio.muted ? "muted" : "speaker");
};

// Muted demos only run on screen. The entire frame is a keyboard-accessible toggle.
for (const scene of $$(".scene")) {
  const video = scene.querySelector("video");
  const name = scene.closest(".feature").querySelector(".label").textContent;
  let visible = false;
  let playing = !paused;
  function preview() {
    if (scene.disabled) return;
    scene.setAttribute("aria-label", (playing ? "Pause " : "Play ") + name + " preview");
    if (!visible || !playing) return video.pause();
    video.play().catch(error => {
      if (error.name === "AbortError" || scene.disabled) return;
      playing = false;
      preview();
    });
  }
  scene.onclick = () => {
    playing = !playing;
    preview();
  };
  video.onerror = () => {
    scene.disabled = true;
    scene.setAttribute("aria-label", video.textContent);
  };
  reduced.addEventListener("change", () => {
    playing = !paused;
    preview();
  });
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    preview();
  }).observe(scene);
}

for (let i = 0; i < 28; i++) {
  const bar = $(".equalizer").appendChild(document.createElement("i"));
  bar.style.height = (22 + 92 * Math.abs(Math.sin(i * .34) * Math.cos(i * 1.45))) + "px";
  bar.style.setProperty("--delay", -(i % 7) * .12 + "s");
}
const reveal = new IntersectionObserver(entries => {
  for (const {target,isIntersecting} of entries) {
    if (!isIntersecting) continue;
    target.classList.remove("waiting");
    if (!paused) target.animate([{opacity:0,translate:"0 30px"},{opacity:1,translate:"0"}],
      {duration:750,easing:"cubic-bezier(.2,.75,.2,1)"});
    reveal.unobserve(target);
  }
});
for (const item of $$(".feature,.extras article,.phones,.plat,.faq")) {
  item.classList.add("waiting");
  reveal.observe(item);
}

const ua = navigator.userAgent;
const os = /Android/.test(ua) ? "android" : /Windows/.test(ua) ? "windows" : /Linux|X11/.test(ua) ? "linux" : null;
for (const platform of $$(".plat")) {
  const help = $('details[data-os="' + platform.dataset.os + '"]');
  help.id = "install-" + platform.dataset.os;
  platform.querySelector(".more a").href = "#" + help.id;
  platform.querySelector(".more a").onclick = () => help.open = true;
  if (platform.dataset.os === os) {
    platform.classList.add("yours");
    help.open = true;
    $("#get").href = platform.querySelector(".btn").href;
    $("#get span").textContent = "Download for " + platform.querySelector("h3").textContent;
  }
}
fetch("https://api.github.com/repos/Agapenordev/sonavelt/releases/latest").then(r => r.ok ? r.json() : null).then(rel => {
  if (!rel) return;
  $("#release").textContent = rel.tag_name;
  $("#release").hidden = false;
  for (const el of $$("[data-size]")) {
    const asset = rel.assets.find(a => a.name === el.dataset.size);
    if (asset) el.textContent = Math.max(1, Math.round(asset.size / 1048576)) + " MB";
  }
}).catch(() => {});
for (const pre of $$("pre:not([data-nocopy])")) {
  if (!navigator.clipboard) break;
  const button = document.createElement("button");
  button.className = "copy-btn";
  button.textContent = "Copy";
  button.onclick = async () => {
    try {
      await navigator.clipboard.writeText(pre.querySelector("code").innerText.trim());
      button.textContent = "Copied";
    } catch {
      button.textContent = "Select the command to copy";
    }
    setTimeout(() => button.textContent = "Copy", 2000);
  };
  pre.append(button);
}

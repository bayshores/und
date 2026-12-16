// Web Audio API synthesizer porting crates/app-gpui/src/sound/synth.rs
// Short, quiet, low tones for every interactive moment; respects settings.

let ctx = null;
let enabled = true;
let gainScale = 1.0;

export function configureSound(on, loudness) {
  enabled = Boolean(on);
  gainScale = loudness === "loud" ? 2.0 : loudness === "medium" ? 1.414 : 1.0;
}

function getCtx() {
  if (!enabled) return null;
  if (!ctx && typeof window !== "undefined") {
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (AudioCtx) ctx = new AudioCtx();
  }
  if (ctx && ctx.state === "suspended") {
    ctx.resume().catch(() => {});
  }
  return ctx;
}

function tone(freq, endFreq, durationSec, peakGain, type = "sine", delay = 0) {
  const ac = getCtx();
  if (!ac) return;
  const now = ac.currentTime + delay;
  const osc = ac.createOscillator();
  const gain = ac.createGain();
  osc.type = type;
  osc.frequency.setValueAtTime(freq, now);
  if (endFreq !== freq) {
    osc.frequency.exponentialRampToValueAtTime(Math.max(20, endFreq), now + durationSec);
  }
  const amp = Math.min(0.28, peakGain * gainScale);
  gain.gain.setValueAtTime(0.0001, now);
  gain.gain.exponentialRampToValueAtTime(amp, now + 0.008);
  gain.gain.exponentialRampToValueAtTime(0.0001, now + durationSec);
  osc.connect(gain);
  gain.connect(ac.destination);
  osc.start(now);
  osc.stop(now + durationSec + 0.01);
}

export function playSound(moment) {
  if (!enabled) return;
  switch (moment) {
    case "select":
      tone(320, 390, 0.065, 0.055, "sine");
      break;
    case "press":
      tone(240, 190, 0.05, 0.06, "triangle");
      break;
    case "view":
      tone(280, 350, 0.085, 0.05, "sine");
      break;
    case "walk_step":
      tone(340, 410, 0.07, 0.05, "sine");
      break;
    case "walk_done":
    case "light_up":
    case "ready":
      tone(330, 330, 0.09, 0.05, "sine", 0);
      tone(440, 440, 0.13, 0.055, "sine", 0.07);
      break;
    case "error":
    case "cannot":
      tone(175, 135, 0.11, 0.07, "triangle");
      break;
    default:
      tone(300, 320, 0.05, 0.04, "sine");
      break;
  }
}

import { mkdir, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { existsSync } from "node:fs";

const require = createRequire(import.meta.url);
let chromium;
try {
  ({ chromium } = await import("playwright"));
} catch {
  const fallback = "/Applications/Codex.app/Contents/Resources/cua_node/lib/node_modules/playwright";
  ({ chromium } = require(fallback));
}

const outDir = new URL("../assets/app-store/", import.meta.url);
await mkdir(outDir, { recursive: true });

const iconSvg = String.raw`
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#2f3037"/>
      <stop offset="1" stop-color="#101114"/>
    </linearGradient>
    <filter id="shadow" x="-30%" y="-30%" width="160%" height="160%">
      <feDropShadow dx="0" dy="28" stdDeviation="30" flood-color="#000" flood-opacity=".34"/>
    </filter>
  </defs>
  <rect width="1024" height="1024" fill="#f5f5f7"/>
  <rect x="72" y="72" width="880" height="880" rx="220" fill="url(#bg)"/>
  <rect x="178" y="354" width="668" height="316" rx="158" fill="#080809" stroke="#42434a" stroke-width="18" filter="url(#shadow)"/>
  <circle cx="350" cy="512" r="92" fill="#ff5f57"/>
  <circle cx="512" cy="512" r="92" fill="#ffbd2e"/>
  <circle cx="674" cy="512" r="92" fill="#28c840"/>
  <circle cx="350" cy="512" r="64" fill="#ff817b" opacity=".32"/>
  <circle cx="512" cy="512" r="64" fill="#ffe08a" opacity=".28"/>
  <circle cx="674" cy="512" r="64" fill="#70e782" opacity=".28"/>
</svg>`;

const screenshots = [
  {
    file: "01-quota-overview.png",
    title: "See your Codex quota at a glance",
    subtitle: "A menu bar traffic light for your 5-hour and weekly usage windows.",
    level: "green",
    five: 72,
    week: 41,
    detail: "Both quota windows are within the safe range",
    footer: "Refreshes quietly in the background through your local Codex CLI.",
  },
  {
    file: "02-low-quota-alerts.png",
    title: "Get warned before limits run out",
    subtitle: "Set yellow and red thresholds, then let macOS notifications handle the rest.",
    level: "yellow",
    five: 24,
    week: 68,
    detail: "At least one quota window is in the warning range",
    footer: "Alerts fire once per threshold and reset automatically after your quota refreshes.",
  },
  {
    file: "03-private-local-monitor.png",
    title: "Private, local, and built for macOS",
    subtitle: "Reads structured quota data from your signed-in Codex CLI without storing credentials.",
    level: "red",
    five: 8,
    week: 33,
    detail: "Codex quota is nearly exhausted. Check the reset time",
    footer: "Independent tool. Not affiliated with, endorsed by, or sponsored by OpenAI.",
  },
];

function lamps(level) {
  return ["red", "yellow", "green"]
    .map((lamp) => `<span class="lamp ${lamp} ${level === lamp ? "active" : ""}"></span>`)
    .join("");
}

function appWindow({ level, five, week, detail }) {
  return String.raw`
  <div class="window">
    <div class="traffic">${lamps(level)}</div>
    <div class="panel">
      <div class="signal-row">
        <div class="mini-light">${lamps(level)}</div>
        <div>
          <div class="status">${level === "green" ? "Quota healthy" : level === "yellow" ? "Watch usage" : "Quota critical"}</div>
          <div class="detail">${detail}</div>
        </div>
        <div class="badge">${level === "green" ? "Connected" : "Live"}</div>
      </div>
      <div class="cards">
        ${quotaCard("5 hours", "Short window", five, five <= 10 ? "red" : five <= 30 ? "yellow" : "green")}
        ${quotaCard("Weekly", "Long window", week, week <= 10 ? "red" : week <= 30 ? "yellow" : "green")}
      </div>
      <div class="settings">
        <div>
          <strong>Alerts & Settings</strong>
          <span>Thresholds, refresh, launch at login</span>
        </div>
        <button>Test notification</button>
      </div>
    </div>
  </div>`;
}

function quotaCard(label, sublabel, value, level) {
  return String.raw`
  <div class="quota-card ${level}">
    <div class="card-head"><div><strong>${label}</strong><span>${sublabel}</span></div><i></i></div>
    <div class="value">${value}<small>%</small></div>
    <div class="bar"><b style="width:${value}%"></b></div>
    <p>Resets in ${label === "5 hours" ? "2h 18m" : "3d 6h"}</p>
  </div>`;
}

function screenshotHtml(config) {
  return String.raw`
<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  * { box-sizing: border-box; }
  body {
    margin: 0;
    width: 2880px;
    height: 1800px;
    overflow: hidden;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Helvetica Neue", Arial, sans-serif;
    color: #151517;
    background:
      radial-gradient(circle at 11% 18%, rgba(40, 200, 64, .16), transparent 31%),
      radial-gradient(circle at 86% 10%, rgba(8, 124, 250, .14), transparent 35%),
      linear-gradient(135deg, #f6f7fb 0%, #ffffff 45%, #eef1f6 100%);
  }
  .canvas {
    width: 2880px;
    height: 1800px;
    padding: 136px 168px;
    display: grid;
    grid-template-columns: 1030px 1fr;
    gap: 128px;
    align-items: center;
  }
  .copy { padding-bottom: 18px; }
  .kicker {
    margin: 0 0 34px;
    color: #62636a;
    font-size: 38px;
    font-weight: 700;
    letter-spacing: .18em;
  }
  h1 {
    margin: 0;
    width: 1000px;
    font-size: 116px;
    line-height: 1.02;
    letter-spacing: 0;
  }
  .subtitle {
    margin: 42px 0 0;
    width: 880px;
    color: #555760;
    font-size: 48px;
    line-height: 1.24;
    letter-spacing: 0;
  }
  .footer {
    margin-top: 76px;
    width: 850px;
    color: #767780;
    font-size: 31px;
    line-height: 1.38;
  }
  .device {
    position: relative;
    height: 1160px;
    border-radius: 52px;
    background: rgba(255,255,255,.84);
    border: 1px solid rgba(60, 60, 67, .16);
    box-shadow: 0 48px 140px rgba(21, 25, 37, .16);
    padding: 76px;
  }
  .menubar {
    height: 76px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 30px;
    border-radius: 24px;
    background: rgba(245, 245, 247, .92);
    color: #33343a;
    font-size: 26px;
    box-shadow: inset 0 0 0 1px rgba(60,60,67,.08);
  }
  .menu-title { display: flex; gap: 28px; align-items: center; font-weight: 650; }
  .menu-right { display: flex; gap: 26px; align-items: center; color: #56575e; }
  .tray-pill {
    display: flex;
    gap: 9px;
    align-items: center;
    padding: 8px 14px;
    border-radius: 999px;
    background: #1d1d20;
    color: #fff;
    font-size: 22px;
    font-weight: 700;
  }
  .tray-dot { width: 18px; height: 18px; border-radius: 50%; background: ${config.level === "red" ? "#ff5f57" : config.level === "yellow" ? "#ffbd2e" : "#28c840"}; }
  .window {
    margin: 66px auto 0;
    width: 620px;
    border-radius: 34px;
    background: #f2f2f7;
    box-shadow: 0 34px 90px rgba(0,0,0,.17);
    overflow: hidden;
    border: 1px solid rgba(60,60,67,.18);
  }
  .traffic {
    height: 58px;
    display: flex;
    align-items: center;
    gap: 12px;
    padding-left: 26px;
    background: rgba(255,255,255,.72);
    border-bottom: 1px solid rgba(60,60,67,.12);
  }
  .lamp { width: 18px; height: 18px; border-radius: 50%; opacity: .28; }
  .lamp.red { background: #ff5f57; }
  .lamp.yellow { background: #ffbd2e; }
  .lamp.green { background: #28c840; }
  .lamp.active { opacity: 1; box-shadow: 0 0 20px currentColor; }
  .panel { padding: 31px; }
  .signal-row {
    display: grid;
    grid-template-columns: auto 1fr auto;
    gap: 24px;
    align-items: center;
    padding: 29px;
    border-radius: 25px;
    background: rgba(255,255,255,.9);
    border: 1px solid rgba(60,60,67,.12);
  }
  .mini-light {
    display: flex;
    gap: 8px;
    padding: 11px;
    border-radius: 999px;
    background: #242428;
  }
  .mini-light .lamp { width: 16px; height: 16px; }
  .status { font-size: 26px; font-weight: 760; letter-spacing: 0; }
  .detail { margin-top: 7px; color: #6e6f77; font-size: 17px; line-height: 1.3; }
  .badge {
    padding: 8px 14px;
    border-radius: 999px;
    color: #188538;
    background: rgba(40,200,64,.12);
    font-size: 16px;
    font-weight: 700;
  }
  .cards { display: grid; grid-template-columns: 1fr 1fr; gap: 18px; margin-top: 20px; }
  .quota-card {
    padding: 25px;
    border-radius: 25px;
    background: rgba(255,255,255,.88);
    border: 1px solid rgba(60,60,67,.12);
  }
  .card-head { display: flex; justify-content: space-between; align-items: start; }
  .card-head strong { display: block; font-size: 21px; }
  .card-head span { display: block; margin-top: 5px; color: #73747c; font-size: 15px; }
  .card-head i { width: 14px; height: 14px; border-radius: 50%; background: #8e8e93; box-shadow: 0 0 0 7px rgba(142,142,147,.1); }
  .quota-card.green .card-head i, .quota-card.green .bar b { background: #28c840; }
  .quota-card.yellow .card-head i, .quota-card.yellow .bar b { background: #ffbd2e; }
  .quota-card.red .card-head i, .quota-card.red .bar b { background: #ff5f57; }
  .value { margin-top: 29px; font-size: 72px; font-weight: 780; letter-spacing: 0; line-height: .9; }
  .value small { margin-left: 5px; color: #73747c; font-size: 25px; }
  .bar { margin-top: 23px; height: 10px; overflow: hidden; border-radius: 999px; background: rgba(118,118,128,.14); }
  .bar b { display: block; height: 100%; border-radius: inherit; }
  .quota-card p { min-height: 42px; margin: 18px 0 0; color: #73747c; font-size: 15px; line-height: 1.35; }
  .settings {
    margin-top: 20px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 25px 27px;
    border-radius: 25px;
    background: rgba(255,255,255,.78);
    border: 1px solid rgba(60,60,67,.12);
  }
  .settings strong { display: block; font-size: 20px; }
  .settings span { display: block; margin-top: 5px; color: #73747c; font-size: 15px; }
  button {
    border: 1px solid rgba(60,60,67,.14);
    border-radius: 14px;
    padding: 12px 17px;
    background: rgba(118,118,128,.08);
    font-size: 15px;
    font-weight: 700;
    color: #1d1d1f;
  }
</style>
</head>
<body>
  <div class="canvas">
    <section class="copy">
      <p class="kicker">QUOTA LIGHT FOR CODEX</p>
      <h1>${config.title}</h1>
      <p class="subtitle">${config.subtitle}</p>
      <p class="footer">${config.footer}</p>
    </section>
    <section class="device">
      <div class="menubar">
        <div class="menu-title"><span>Finder</span><span>File</span><span>Edit</span></div>
        <div class="menu-right"><span class="tray-pill"><i class="tray-dot"></i>5h ${config.five}% · W ${config.week}%</span><span>Sat 3:26 PM</span></div>
      </div>
      ${appWindow(config)}
    </section>
  </div>
</body>
</html>`;
}

const chromePath = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const browser = await chromium.launch({
  executablePath: existsSync(chromePath) ? chromePath : undefined,
});
try {
  const page = await browser.newPage({ viewport: { width: 2880, height: 1800 }, deviceScaleFactor: 1 });

  await page.setViewportSize({ width: 1024, height: 1024 });
  await page.setContent(`<!doctype html><html><body style="margin:0">${iconSvg}</body></html>`);
  await page.screenshot({ path: new URL("app-icon-1024.png", outDir).pathname, type: "png" });

  await writeFile(new URL("app-icon-source.svg", outDir), iconSvg.trim());

  await page.setViewportSize({ width: 2880, height: 1800 });
  for (const screenshot of screenshots) {
    await page.setContent(screenshotHtml(screenshot), { waitUntil: "load" });
    await page.screenshot({
      path: new URL(screenshot.file, outDir).pathname,
      type: "png",
      clip: { x: 0, y: 0, width: 2880, height: 1800 },
    });
  }
} finally {
  await browser.close();
}

console.log(`Rendered ${screenshots.length + 1} PNG assets to ${outDir.pathname}`);

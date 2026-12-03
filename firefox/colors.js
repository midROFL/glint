let port = null;
// where each download was last time, to work out its speed
const last = new Map();
let waiting = false;

async function report() {
  if (!port) {
    return;
  }
  const found = await browser.downloads.search({ orderBy: ["-startTime"], limit: 8 });
  const now = Date.now();
  const downloads = found.map((d) => {
    const before = last.get(d.id);
    let speed = before ? before.speed : 0;
    // reports can come close together, which would make the speed jumpy
    if (!before || now - before.time > 300) {
      if (before) {
        speed = ((d.bytesReceived - before.got) * 1000) / (now - before.time);
      }
      last.set(d.id, { got: d.bytesReceived, time: now, speed });
    }
    const state = d.paused && d.state === "in_progress" ? "paused" : d.state;
    return { id: d.id, path: d.filename, got: d.bytesReceived, total: d.totalBytes, speed: Math.max(0, speed), state };
  });
  port.postMessage({ downloads });
  // Firefox doesn't say when more bytes arrive, so keep looking while something's going
  if (!waiting && downloads.some((d) => d.state === "in_progress")) {
    waiting = true;
    setTimeout(() => {
      waiting = false;
      report();
    }, 1000);
  }
}

async function obey(order) {
  try {
    await browser.downloads[order.do](order.id);
  } catch (e) {
    // it already finished or was removed
  }
  report();
}

function connect() {
  port = browser.runtime.connectNative("glint");
  port.onMessage.addListener((message) => {
    if (message.do) {
      obey(message);
      return;
    }
    // without "system" here, websites would turn dark too
    const properties = { color_scheme: "dark", content_color_scheme: "system" };
    browser.theme.update({ colors: message, properties });
  });
  port.onDisconnect.addListener(() => {
    port = null;
    browser.theme.reset();
    // Glint isn't running, so try again later
    setTimeout(connect, 10000);
  });
  report();
}

browser.downloads.onCreated.addListener(report);
browser.downloads.onChanged.addListener(report);
browser.downloads.onErased.addListener(report);
connect();

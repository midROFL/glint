function connect() {
  const port = browser.runtime.connectNative("glint");
  port.onMessage.addListener((colors) => {
    // without "system" here, websites would turn dark too
    const properties = { color_scheme: "dark", content_color_scheme: "system" };
    browser.theme.update({ colors, properties });
  });
  port.onDisconnect.addListener(() => {
    browser.theme.reset();
    // Glint isn't running, so try again later
    setTimeout(connect, 10000);
  });
}

connect();

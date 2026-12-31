// The CSP refuses inline scripts and styles, so both are separate files.
const status = document.getElementById("status");

window.orbit.theme.current().then((theme) => {
  document.body.style.background = theme.background;
  document.body.style.color = theme.text;
});

document.getElementById("ping").addEventListener("click", async () => {
  try {
    await window.orbit.commands.run("ping");
    status.textContent = "Ping sent.";
  } catch (error) {
    status.textContent = `Ping failed: ${error.message}`;
  }
});

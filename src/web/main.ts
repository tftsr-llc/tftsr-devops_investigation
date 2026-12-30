/** Entry point of the web edition: sign in, apply host defaults, start the app. */

import { api, post, setToken } from "./core";
import { presetDeviceModels } from "./defaults";
import { host } from "./host";
import { installInsecureContextFallbacks } from "./insecureContext";

interface WebConfig {
  tiinyGateway: boolean;
}

function signIn(): Promise<WebConfig> {
  const form = document.createElement("form");
  form.style.cssText = "display:flex;flex-direction:column;gap:8px;max-width:320px;margin:20vh auto;font-family:sans-serif";
  form.innerHTML =
    '<h1 style="font-size:18px">TRCAA</h1>' +
    '<input type="password" autocomplete="current-password" placeholder="Password or Tiiny API key" required style="padding:8px">' +
    '<button type="submit" style="padding:8px">Sign in</button><p role="alert"></p>';
  document.body.appendChild(form);
  return new Promise((resolve) => {
    form.onsubmit = async (event) => {
      event.preventDefault();
      try {
        const password = form.querySelector("input")!.value;
        setToken(((await post("login", { password })) as { token: string }).token);
        const config = (await api("config")) as WebConfig;
        form.remove();
        resolve(config);
      } catch (error) {
        form.querySelector("p")!.textContent = String(error);
      }
    };
  });
}

async function start(): Promise<void> {
  installInsecureContextFallbacks();
  const config = await (api("config") as Promise<WebConfig>).catch(signIn);
  // A later 401 means the server restarted; reloading shows the sign-in form.
  window.addEventListener("trcaa:signed-out", () => location.reload(), { once: true });
  host.tiinyGateway = config.tiinyGateway;
  if (config.tiinyGateway) {
    // The app still works without the preset, so a failure only logs.
    await presetDeviceModels().catch((e) => console.warn("Could not preset the Tiiny models:", e));
  }
  await import("../main");
}

void start();

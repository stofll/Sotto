import desktop from "../../desktop/vite.config.ts";

export default async (env) => {
  const config = await desktop(env);
  return {
    ...config,
    experimental: { ...config.experimental, bundledDev: true },
    // The bundled client can execute before React Refresh installs its preamble.
    // Tests do not edit sources. React still runs in development StrictMode.
    server: { ...config.server, hmr: false },
  };
};

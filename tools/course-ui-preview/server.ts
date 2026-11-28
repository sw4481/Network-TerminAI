import { createServer } from 'vite';
import react from '@vitejs/plugin-react';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('.', import.meta.url));
const mock = fileURLToPath(new URL('mock.ts', import.meta.url));
const server = await createServer({ configFile: false, root, publicDir: false, plugins: [react()], resolve: { alias: [{ find: /^@tauri-apps\/api\/core$/, replacement: mock }, { find: /^@tauri-apps\/plugin-dialog$/, replacement: mock }] }, server: { host: '127.0.0.1', port: 1431, strictPort: true, fs: { allow: [fileURLToPath(new URL('../..', import.meta.url)), fileURLToPath(new URL('../../../', import.meta.resolve('vite')))] } } });
await server.listen();
console.log('Synthetic Learning preview: http://127.0.0.1:1431/?state=material');
for (const signal of ['SIGINT', 'SIGTERM'] as const) process.on(signal, async () => { await server.close(); process.exit(0); });

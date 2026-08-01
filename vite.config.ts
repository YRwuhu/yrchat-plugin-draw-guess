import react from '@vitejs/plugin-react';
import yrchatPlugin from '@yrchat/plugin-vite';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react(), yrchatPlugin()],
  base: './',
  build: {
    sourcemap: false,
    target: 'es2020',
  },
});

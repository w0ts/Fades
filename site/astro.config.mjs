import { defineConfig } from 'astro/config';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig({
  // The app's site is https://w0ts.github.io/Fades/ (a project page, so under /Fades).
  site: 'https://w0ts.github.io',
  base: '/Fades',
  // URLs without a trailing slash: /es is built as es.html, which GitHub Pages serves at /es.
  trailingSlash: 'never',
  build: { format: 'file' },
  i18n: {
    locales: ['en', 'es'],
    defaultLocale: 'en',
    routing: { prefixDefaultLocale: false },
  },
  vite: {
    plugins: [tailwindcss()],
  },
});

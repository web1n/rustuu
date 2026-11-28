import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig(({ command }) => {
	return {
		plugins: [
			tailwindcss(),
			vue(),
		],
		base: './',
		clearScreen: false,
		server: {
			host: '127.0.0.1',
			port: 1420,
			strictPort: true,
		},
		build: {
			target: 'es2022',
			cssMinify: 'lightningcss',
			cssCodeSplit: true,
		},
	};
});

import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';
import tailwindcss from '@tailwindcss/vite';
import AutoImport from 'unplugin-auto-import/vite';
import { NaiveUiResolver } from 'unplugin-vue-components/resolvers';
import Components from 'unplugin-vue-components/vite';

export default defineConfig(({ command }) => {
	return {
		plugins: [
			tailwindcss(),
			vue(),
			AutoImport({
				imports: [{ 'naive-ui': ['useNotification', 'useOsTheme'] }],
				dts: 'src-frontend/auto-imports.d.ts',
			}),
			Components({
				resolvers: [NaiveUiResolver()],
				dts: 'src-frontend/components.d.ts',
			}),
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

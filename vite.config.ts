import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';
import tailwindcss from '@tailwindcss/vite';
import AutoImport from 'unplugin-auto-import/vite';
import { NaiveUiResolver } from 'unplugin-vue-components/resolvers';
import Components from 'unplugin-vue-components/vite';
import { ViteImageOptimizer } from 'vite-plugin-image-optimizer';

export default defineConfig(({ command }) => {
	const now = new Date();
	const buildDate = [
		now.getFullYear(),
		String(now.getMonth() + 1).padStart(2, '0'),
		String(now.getDate()).padStart(2, '0'),
	].join('-');

	return {
		define: {
			__BUILD_DATE__: JSON.stringify(buildDate),
		},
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
			...(command === 'build'
				? [
						ViteImageOptimizer({
							cache: true,
							cacheLocation: 'node_modules/.vite/image-optimizer',
							png: {
								compressionLevel: 9,
								effort: 10,
								palette: true,
								quality: 82,
							},
							jpeg: { quality: 82 },
							webp: { lossless: false, quality: 82 },
							avif: { lossless: false, quality: 65 },
						}),
					]
				: []),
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

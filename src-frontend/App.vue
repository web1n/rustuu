<script setup lang="ts">
import { computed } from 'vue';
import { darkTheme, type GlobalThemeOverrides } from 'naive-ui';
import AppView from './AppView.vue';

const osTheme = useOsTheme();
const theme = computed(() => (osTheme.value === 'dark' ? darkTheme : null));
const themeOverrides: GlobalThemeOverrides = {
	common: {
		primaryColor: '#2563eb',
		primaryColorHover: '#1d4ed8',
		primaryColorPressed: '#1e40af',
		borderRadius: '0.75rem',
	},
};
</script>

<template>
	<n-config-provider :theme="theme" :theme-overrides="themeOverrides">
		<n-global-style />
		<n-notification-provider placement="top-left" :max="4" container-class="select-none">
			<AppView />
		</n-notification-provider>
	</n-config-provider>
</template>

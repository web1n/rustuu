<script setup lang="ts">
const emit = defineEmits<{
	settings: [];
	logs: [];
}>();
</script>

<template>
	<footer class="border-t border-gray-200/80 bg-white/60 dark:border-gray-700 dark:bg-gray-900/60">
		<div class="mx-auto flex w-full max-w-7xl items-center justify-end gap-2 px-4 py-1 sm:px-6">
			<n-button size="tiny" @click="emit('logs')">Logs</n-button>
			<n-button size="tiny" @click="emit('settings')">Settings</n-button>
		</div>
	</footer>
</template>

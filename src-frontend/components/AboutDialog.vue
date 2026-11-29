<script setup lang="ts">
import { onMounted, ref } from 'vue';
import appIcon from '../../src-tauri/icons/128x128.png';
import { invokeTauri, isTauriRuntime } from '../services/tauri';

const buildDate = __BUILD_DATE__;
const inTauri = isTauriRuntime();
const version = ref(inTauri ? '' : 'Development build');
const show = defineModel<boolean>('open', { required: true });

onMounted(async () => {
	if (!inTauri) return;
	try {
		version.value = await invokeTauri('get_app_version');
	} catch {
		version.value = 'Unknown version';
	}
});
</script>

<template>
	<n-modal v-model:show="show" :mask-closable="false">
		<n-card
			class="w-[calc(100vw-2rem)] max-w-sm select-none"
			size="small"
			closable
			@close="show = false"
		>
			<div class="flex flex-col items-center gap-3 py-3 text-center">
				<img :src="appIcon" alt="" width="64" height="64" />
				<h3 class="m-0 text-lg font-semibold">rustuu</h3>
				<p v-if="version" class="m-0 text-sm text-gray-500 dark:text-gray-400">
					{{ version }} / {{ buildDate }}
				</p>
				<p class="m-0 text-sm text-gray-500 dark:text-gray-400">
					This is a third-party project and is not affiliated with any other entity
				</p>
			</div>

			<template #footer>
				<div class="flex justify-end">
					<n-button type="primary" @click="show = false">OK</n-button>
				</div>
			</template>
		</n-card>
	</n-modal>
</template>

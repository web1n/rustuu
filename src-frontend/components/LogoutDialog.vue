<script setup lang="ts">
const { busy } = defineProps<{
	busy: boolean;
}>();

const emit = defineEmits<{
	confirm: [];
}>();

const show = defineModel<boolean>('open', { required: true });
</script>

<template>
	<n-modal v-model:show="show" :mask-closable="false" :close-on-esc="!busy">
		<n-card
			class="w-[calc(100vw-2rem)] max-w-md select-none"
			title="Log Out"
			size="small"
			closable
			@close="show = false"
		>
			<p class="m-0 text-gray-600 dark:text-gray-300">Log out of your account?</p>
			<template #footer>
				<div class="flex justify-end gap-2">
					<n-button :disabled="busy" @click="show = false">Cancel</n-button>
					<n-button type="error" :loading="busy" @click="emit('confirm')">Log Out</n-button>
				</div>
			</template>
		</n-card>
	</n-modal>
</template>

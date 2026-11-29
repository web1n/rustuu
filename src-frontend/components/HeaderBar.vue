<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { DropdownOption } from 'naive-ui';
import type { AppStatus } from '../types';

const emit = defineEmits<{
	bind: [];
	refresh: [];
	reconnect: [];
	logout: [];
	settings: [];
	about: [];
}>();

const props = defineProps<{
	status: AppStatus;
	busy: boolean;
}>();

const avatarError = ref(false);
const avatarText = computed(() => (props.status.account || 'U').slice(0, 1).toUpperCase());
const avatarUrl = computed(() => props.status.avatar);
const accountMenuOptions = computed<DropdownOption[]>(() => [
	{ label: 'Settings', key: 'settings' },
	{ label: 'About', key: 'about' },
	{ type: 'divider', key: 'divider' },
	{
		label: props.status.is_bound ? 'Log Out' : 'Log In',
		key: props.status.is_bound ? 'logout' : 'login',
	},
]);

function onAvatarError(): void {
	avatarError.value = true;
}

function onAccountMenuSelect(key: string | number): void {
	if (key === 'logout') emit('logout');
	if (key === 'settings') emit('settings');
	if (key === 'about') emit('about');
	if (key === 'login') emit('bind');
}

watch(avatarUrl, () => {
	avatarError.value = false;
});
</script>

<template>
	<header class="mx-auto flex w-full max-w-7xl items-center justify-end gap-3 px-4 pt-5 sm:px-6">
		<div class="flex items-center gap-3">
			<div class="flex items-center gap-2">
				<n-button
					v-if="status.account_service === 'unavailable'"
					type="warning"
					size="small"
					:disabled="busy"
					@click="emit('refresh')"
				>
					Refresh Account Service
				</n-button>
				<n-tag v-if="status.connection === 'reconnecting'" type="warning" :bordered="false">
					Reconnecting
				</n-tag>
				<n-button
					v-else-if="status.connection === 'disconnected'"
					type="error"
					size="small"
					:disabled="busy"
					@click="emit('reconnect')"
				>
					Reconnect
				</n-button>
			</div>
			<h3 class="m-0 text-lg font-bold leading-none">rustuu</h3>
			<n-dropdown
				:options="accountMenuOptions"
				:disabled="busy"
				placement="bottom-end"
				@select="onAccountMenuSelect"
			>
				<n-button
					:type="status.is_bound ? 'primary' : 'success'"
					tertiary
					circle
					:disabled="busy"
					:title="status.account || 'Account menu'"
					:aria-label="status.account || 'Account menu'"
				>
					<n-avatar
						:src="avatarUrl && !avatarError ? avatarUrl : undefined"
						round
						size="small"
						@error="onAvatarError"
					>
						{{ avatarText }}
					</n-avatar>
				</n-button>
			</n-dropdown>
		</div>
	</header>
</template>

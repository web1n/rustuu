<script setup lang="ts">
import { computed } from 'vue';
import type { CardThemeOverrides } from 'naive-ui';
import GameSelector from './GameSelector.vue';
import type { AppStatus, GameOption, ZoneSelection, ZoneSelectionOption } from '../types';

const props = defineProps<{
	status: AppStatus;
	busy: boolean;
	operation: 'idle' | 'starting' | 'stopping';
	games: GameOption[];
	zones: ZoneSelectionOption[];
	accelerationStatus: { text: string; type: 'default' | 'success' | 'warning' };
}>();

const emit = defineEmits<{
	start: [];
	stop: [];
}>();

const gameId = defineModel<string>('gameId', { required: true });
const zoneSelection = defineModel<ZoneSelection>('zoneSelection', { required: true });
const osTheme = useOsTheme();
const cardThemeOverrides = computed<CardThemeOverrides>(() => ({
	color: osTheme.value === 'dark' ? 'rgba(24, 24, 28, 0.6)' : 'rgba(255, 255, 255, 0.6)',
}));

const accelerationButtonText = computed(() => {
	if (props.status.acceleration.phase === 'starting') return 'Starting';
	if (props.operation === 'starting') return 'Connecting';
	if (props.operation === 'stopping') return 'Stopping';
	return props.status.acceleration.phase === 'active' ? 'Stop' : 'Start';
});

const accelerationButtonDisabled = computed(
	() =>
		props.busy ||
		props.operation !== 'idle' ||
		props.status.acceleration.phase === 'starting' ||
		!props.status.is_bound ||
		!props.status.control_bound ||
		props.status.account_service !== 'available' ||
		(props.status.acceleration.phase !== 'active' &&
			(!gameId.value || !zoneSelection.value.zoneId)),
);
</script>

<template>
	<main class="mx-auto flex w-full max-w-6xl flex-1 items-end justify-end p-4">
		<div class="min-w-0 w-full sm:w-2/3">
			<n-card
				class="w-full"
				:theme-overrides="cardThemeOverrides"
				size="large"
				aria-label="Game Acceleration"
			>
				<div class="mb-4 grid min-w-0 gap-1">
					<div class="flex items-center justify-between gap-4">
						<div class="text-sm font-medium text-gray-600 dark:text-gray-300">
							Game Acceleration
						</div>
						<n-tag :type="accelerationStatus.type" :bordered="false" size="small">
							{{ accelerationStatus.text }}
						</n-tag>
					</div>
					<h1 class="m-0 min-w-0 w-full text-xl font-semibold leading-tight sm:text-4xl">
						<n-ellipsis class="w-full">
							<template v-if="status.acceleration.game">
								{{ status.acceleration.game }}
								<template v-if="status.acceleration.zone">
									· {{ status.acceleration.zone }}
								</template>
							</template>
							<template v-else>Inactive</template>
						</n-ellipsis>
					</h1>
				</div>
				<section class="grid gap-3" aria-label="Acceleration controls">
					<GameSelector
						v-model:game-id="gameId"
						v-model:zone-selection="zoneSelection"
						:games="games"
						:zones="zones"
						:disabled="
							busy ||
							operation !== 'idle' ||
							status.acceleration.phase !== 'idle' ||
							!status.is_bound ||
							!status.control_bound ||
							status.account_service !== 'available'
						"
					/>
					<n-button
						size="large"
						block
						strong
						attr-type="button"
						:type="status.acceleration.phase === 'active' ? 'error' : 'primary'"
						:disabled="accelerationButtonDisabled"
						:loading="operation !== 'idle' || status.acceleration.phase === 'starting'"
						@click="status.acceleration.phase === 'active' ? emit('stop') : emit('start')"
					>
						{{ accelerationButtonText }}
					</n-button>
				</section>
			</n-card>
		</div>
	</main>
</template>

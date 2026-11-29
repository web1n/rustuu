<script setup lang="ts">
import { computed } from 'vue';
import type { SelectGroupOption, SelectOption, SelectRenderLabel, SelectRenderTag } from 'naive-ui';
import type { GameOption, ZoneSelection, ZoneSelectionOption } from '../types';

const props = defineProps<{
	games: GameOption[];
	zones: ZoneSelectionOption[];
	disabled: boolean;
}>();

const gameId = defineModel<string>('gameId', { required: true });
const zoneSelection = defineModel<ZoneSelection>('zoneSelection', { required: true });

const nameCollator = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

const gameOptions = computed(() =>
	[...props.games]
		.sort((left, right) => nameCollator.compare(left.name, right.name))
		.map((game) => ({
			label: game.name,
			value: game.id,
		})),
);
const zoneOptions = computed(() => {
	const sortedZones = [...props.zones].sort((left, right) => {
		if (left.zoneName === '智能匹配') return -1;
		if (right.zoneName === '智能匹配') return 1;
		const zoneNameOrder = nameCollator.compare(left.zoneName, right.zoneName);
		if (zoneNameOrder !== 0) return zoneNameOrder;
		const zoneIdOrder = nameCollator.compare(left.zoneId, right.zoneId);
		if (zoneIdOrder !== 0) return zoneIdOrder;
		return nameCollator.compare(left.serverName ?? '', right.serverName ?? '');
	});
	const groupedZoneIds = new Set(
		sortedZones
			.filter((zone) => zone.serverName && zone.serverName !== '所有服务器')
			.map((zone) => zone.zoneId),
	);
	const options: Array<SelectOption | SelectGroupOption> = [];
	const groupedOptions = new Map<string, SelectOption[]>();

	for (const zone of sortedZones) {
		const option = { label: zone.label, value: zone.key };
		if (!groupedZoneIds.has(zone.zoneId)) {
			options.push(option);
			continue;
		}

		let children = groupedOptions.get(zone.zoneId);
		if (!children) {
			children = [];
			groupedOptions.set(zone.zoneId, children);
			options.push({
				type: 'group',
				key: `zone-group:${zone.zoneId}`,
				label: zone.zoneName,
				children,
			});
		}
		children.push({ ...option, menuLabel: zone.serverName || zone.zoneName });
	}

	return options;
});

const renderZoneLabel: SelectRenderLabel = (option) =>
	String(option.menuLabel ?? option.label ?? '');
const renderSelectedZone: SelectRenderTag = ({ option }) => String(option.label ?? '');

const selectedGameId = computed({
	get: () => gameId.value || null,
	set: (value: string | number | null) => {
		if (value !== null) gameId.value = String(value);
	},
});

const selectedZoneKey = computed({
	get: () => props.zones.find(isSelected)?.key ?? null,
	set: (value: string | number | null) => {
		if (value === null) return;
		const zone = props.zones.find((item) => item.key === String(value));
		if (zone) zoneSelection.value = { zoneId: zone.zoneId, serverId: zone.serverId };
	},
});

function isSelected(zone: ZoneSelectionOption): boolean {
	return (
		zone.zoneId === zoneSelection.value.zoneId &&
		(!zoneSelection.value.serverId ||
			!zone.serverId ||
			zone.serverId === zoneSelection.value.serverId)
	);
}
</script>

<template>
	<div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
		<n-select
			v-model:value="selectedGameId"
			:options="gameOptions"
			:disabled="disabled"
			filterable
			virtual-scroll
			:clearable="false"
			placeholder="Select a game"
			aria-label="Select a game"
		/>
		<n-select
			v-model:value="selectedZoneKey"
			:options="zoneOptions"
			:render-label="renderZoneLabel"
			:render-tag="renderSelectedZone"
			:disabled="disabled || !gameId"
			filterable
			virtual-scroll
			:clearable="false"
			placeholder="Select a region or server"
			aria-label="Select a region or server"
		/>
	</div>
</template>

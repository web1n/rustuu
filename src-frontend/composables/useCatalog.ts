import { computed, ref, watch, type Ref } from 'vue';
import type {
	AppStatus,
	GameCatalog,
	GameOption,
	ZoneOption,
	ZoneSelection,
	ZoneSelectionOption,
} from '../types';
import type { TauriCommand } from '../services/tauri';

function preferredZone(game: GameOption | undefined): ZoneOption | undefined {
	return game?.zones.find((zone) => zone.zone_auto || zone.name === '智能匹配') ?? game?.zones[0];
}

function preferredZoneId(game: GameOption | undefined): string {
	return preferredZone(game)?.id ?? '';
}

function preferredServerId(zone: ZoneOption | undefined): string | null {
	return zone?.server_id ?? zone?.servers[0]?.id ?? null;
}

function serverBelongsToZone(zone: ZoneOption | undefined, serverId: string | null): boolean {
	return Boolean(serverId && zone?.servers.some((server) => server.id === serverId));
}

function selectionLabel(zone: ZoneOption, serverName: string): string {
	return serverName && serverName !== '所有服务器' ? `${zone.name} - ${serverName}` : zone.name;
}

function zoneSelectionOptions(game: GameOption | undefined): ZoneSelectionOption[] {
	return (
		game?.zones.flatMap<ZoneSelectionOption>((zone) => {
			if (zone.servers.length === 0) {
				return [
					{
						key: zone.id,
						zoneId: zone.id,
						serverId: null,
						zoneName: zone.name,
						serverName: null,
						label: zone.name,
					},
				];
			}
			return zone.servers.map((server) => ({
				key: `${zone.id}:${server.id}`,
				zoneId: zone.id,
				serverId: server.id,
				zoneName: zone.name,
				serverName: server.name,
				label: selectionLabel(zone, server.name),
			}));
		}) || []
	);
}

function findZone(game: GameOption | undefined, zoneId: string): ZoneOption | undefined {
	return game?.zones.find((zone) => zone.id === zoneId);
}

export function useCatalog(command: TauriCommand, status: Ref<AppStatus>, inTauri: boolean) {
	const catalog = ref<GameCatalog | null>(null);
	const gameId = ref('');
	const zoneSelection = ref<ZoneSelection>({ zoneId: '', serverId: null });

	const selectedGame = computed(() =>
		catalog.value?.games.find((game) => game.id === gameId.value),
	);
	const zones = computed(() => zoneSelectionOptions(selectedGame.value));

	function clearCatalog(): void {
		catalog.value = null;
		gameId.value = '';
		zoneSelection.value = { zoneId: '', serverId: null };
	}

	async function loadCatalog(): Promise<void> {
		if (!inTauri) return;

		const response = await command('get_game_catalog');
		catalog.value = response.catalog;
		if (!catalog.value) {
			clearCatalog();
			return;
		}

		const activeGame = catalog.value.games.find(
			(game) => game.name === status.value.acceleration.game,
		);
		const savedGame = response.selection?.game_id
			? catalog.value.games.find((game) => game.id === response.selection?.game_id)
			: undefined;
		const currentGame = catalog.value.games.find((game) => game.id === gameId.value);
		const selected = activeGame || savedGame || currentGame;

		gameId.value = selected?.id || '';

		const activeZone = selected?.zones.find((zone) => zone.name === status.value.acceleration.zone);
		const savedZone = response.selection?.zone_id
			? selected?.zones.find((zone) => zone.id === response.selection?.zone_id)
			: undefined;
		let zoneId = activeZone?.id || savedZone?.id || zoneSelection.value.zoneId;

		if (!zoneId || !zones.value.some((zone) => zone.zoneId === zoneId)) {
			zoneId = preferredZoneId(selected);
		}

		const selectedZone = findZone(selected, zoneId);
		const serverId = serverBelongsToZone(selectedZone, response.selection?.server_id ?? null)
			? (response.selection?.server_id ?? null)
			: preferredServerId(selectedZone);
		zoneSelection.value = { zoneId, serverId };
	}

	watch(
		() => status.value.acceleration.game,
		(gameName) => {
			if (!gameName || !catalog.value) return;
			const game = catalog.value.games.find((item) => item.name === gameName);
			if (!game) return;
			const sameGame = gameId.value === game.id;
			gameId.value = game.id;
			const zone = game.zones.find((item) => item.name === status.value.acceleration.zone);
			const zoneId = zone?.id || preferredZoneId(game);
			const selectedZone = zone || preferredZone(game);
			const serverId =
				!sameGame || !serverBelongsToZone(selectedZone, zoneSelection.value.serverId)
					? preferredServerId(selectedZone)
					: zoneSelection.value.serverId;
			zoneSelection.value = { zoneId, serverId };
		},
	);

	watch(
		() => status.value.acceleration.zone,
		(zoneName) => {
			if (!zoneName || !selectedGame.value) return;
			const zone = selectedGame.value.zones.find((item) => item.name === zoneName);
			if (zone) {
				zoneSelection.value = {
					zoneId: zone.id,
					serverId: serverBelongsToZone(zone, zoneSelection.value.serverId)
						? zoneSelection.value.serverId
						: preferredServerId(zone),
				};
			}
		},
	);

	watch(gameId, (value) => {
		if (!value) {
			zoneSelection.value = { zoneId: '', serverId: null };
			return;
		}
		const currentZone = findZone(selectedGame.value, zoneSelection.value.zoneId);
		if (!zones.value.some((zone) => zone.zoneId === zoneSelection.value.zoneId)) {
			const zone = preferredZone(selectedGame.value);
			zoneSelection.value = {
				zoneId: zone?.id || preferredZoneId(selectedGame.value),
				serverId: preferredServerId(zone),
			};
		} else if (!serverBelongsToZone(currentZone, zoneSelection.value.serverId)) {
			zoneSelection.value = {
				zoneId: zoneSelection.value.zoneId,
				serverId: preferredServerId(currentZone),
			};
		}
	});

	return {
		catalog,
		gameId,
		zoneSelection,
		zones,
		clearCatalog,
		loadCatalog,
	};
}

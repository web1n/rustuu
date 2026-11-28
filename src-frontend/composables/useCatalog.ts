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

	return {
		catalog,
		gameId,
		zoneSelection,
		zones,
		clearCatalog,
	};
}

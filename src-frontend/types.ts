export type RouterInfo = {
	mac: string;
	model: string;
	type: string;
};

export type AccelerationStatus = {
	phase: 'idle' | 'starting' | 'active';
	game: string | null;
	zone: string | null;
};

export type ZoneOption = {
	id: string;
	name: string;
	server_id: string | null;
	server_name: string | null;
	servers: Array<{
		id: string;
		name: string;
	}>;
	server_auto: boolean;
	zone_auto: boolean;
};

export type ZoneSelection = {
	zoneId: string;
	serverId: string | null;
};

export type ZoneSelectionOption = {
	key: string;
	zoneName: string;
	serverName: string | null;
	label: string;
} & ZoneSelection;

export type GameOption = {
	id: string;
	name: string;
	support_fence_mode: number;
	zones: ZoneOption[];
};

export type GameCatalog = {
	games: GameOption[];
};

export type SavedSelection = {
	game_id: string | null;
	game_name: string | null;
	zone_id: string | null;
	zone_name: string | null;
	server_id: string | null;
};

export type CatalogResponse = {
	catalog: GameCatalog | null;
	selection: SavedSelection | null;
};

export type AppStatus = {
	connection: 'connected' | 'reconnecting' | 'disconnected';
	account_service: 'unknown' | 'available' | 'unavailable';
	is_bound: boolean;
	control_bound: boolean;
	acceleration: AccelerationStatus;
	router: RouterInfo;
	account: string | null;
	avatar: string | null;
	message: string | null;
};

export type AppNoticeKind = 'success' | 'error' | 'info' | 'warning';
export type AppNotifier = (kind: AppNoticeKind, text: string) => void;
export type AppNotification = {
	kind: AppNoticeKind;
	message: string;
};

export type LogRecord = {
	id: string;
	timestamp_ms: number;
	level: 'trace' | 'debug' | 'info' | 'warn' | 'error';
	source: 'desktop' | 'engine';
	target: string;
	message: string;
	fields?: Record<string, string>;
};

export type SettingValue = boolean | number | string;

export type AppSettings = Record<string, SettingValue>;

export type SettingType =
	{ kind: 'boolean' } | { kind: 'text' } | { kind: 'number'; min: number; max: number };

export type SettingDefinition = {
	key: string;
	label: string;
	group: string;
	setting_type: SettingType;
	default: string | number | boolean;
};

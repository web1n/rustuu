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


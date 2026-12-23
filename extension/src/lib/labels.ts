/** Names that come from the service in English. Listed here so that they can be translated. */

/** Marks a text for translation without translating it. */
const N_ = (text: string) => text;

export const LABELS: ReadonlySet<string> = new Set([
    // cpu
    N_('Usage'), N_('User'), N_('System'), N_('Waiting for disks'), N_('Frequency'), N_('Highest frequency'), N_('Power'),
    N_('Core %d'), N_('Core %d frequency'), N_('Power of processor %d'),
    // memory
    N_('Used'), N_('Available'), N_('Cached'), N_('Free'), N_('Total'), N_('Swap usage'), N_('Swap used'), N_('Swap total'),
    N_('Compressed memory: content'), N_('Compressed memory: size in RAM'), N_('Compression'),
    // network
    N_('Download'), N_('Upload'), N_('Received'), N_('Sent'), N_('Wi-Fi quality'), N_('Wi-Fi signal'), N_('Ethernet'),
    N_('Mobile broadband'),
    // storage
    N_('Read'), N_('Write'), N_('Busy'), N_('Space used'), N_('Size'),
    // graphics
    N_('Memory usage'), N_('Memory used'), N_('Memory'), N_('Temperature'), N_('Hottest spot'), N_('Memory temperature'),
    N_('Clock'), N_('Memory clock'), N_('Fan'), N_('Video encoder'), N_('Video decoder'), N_('Active time'),
    // sensors
    N_('Average'), N_('Highest'), N_('Processor'), N_('Mainboard'), N_('Laptop'), N_('Memory module %d'), N_('USB-C port'),
    N_('Fan %d'), N_('Input %d'), N_('Sensor %d'), N_('Package id %d'), N_('Voltage'), N_('Current'),
    // battery
    N_('Charge'), N_('State'), N_('Time left'), N_('Energy'), N_('Energy when full'), N_('Health'), N_('Charge cycles'),
    // system
    N_('Load, 1 minute'), N_('Load, 5 minutes'), N_('Load, 15 minutes'), N_('Running threads'), N_('Threads'), N_('Up for'),
    N_('Open files'), N_('Waiting for the processor'), N_('Waiting for memory'),
    // sections and their notes
    N_('Network'), N_('Storage'), N_('Sensors'), N_('Graphics'), N_('Battery'),
    N_('%s of %s'), N_('%s free of %s'), N_('Wi-Fi %s'), N_('Average %s'), N_('Up for %s'), N_('Asleep'), N_('Full in %s'),
    N_('%s left'), N_('Charging'), N_('Discharging'), N_('Not charging'), N_('Full'), N_('Swap '),
    N_('R '), N_('W '), N_('Load '),
]);

/** Translate a name; `Core 12` is looked up as `Core %d`. Names of hardware stay as they are. */
export function translate(text: string, gettext: (text: string) => string): string {
    if (LABELS.has(text))
        return gettext(text);
    const number = /\d+/.exec(text)?.[0];
    if (number === undefined)
        return text;
    const pattern = text.replace(number, '%d');
    return LABELS.has(pattern) ? gettext(pattern).replace('%d', number) : text;
}

export const BATTERY_STATES = ['', 'Charging', 'Discharging', 'Not charging', 'Full'] as const;

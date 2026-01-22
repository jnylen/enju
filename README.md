# enju
An irc bot written in Rust, that aims to be reasonably fast and offers easy extensibility (via PRs ;)).

# Usage
Have nightly rust installed, preferably via rustup.rs

Compile with ```$ cargo build --release```, or ```$ cargo rustc --release -- -C lto```.

The additional dependencies (on debian) are `libssl-dev` and `pkg-config`.

Run with ```$ target/release/enju /path/to/config```, see exaple_config.toml for an example configuration.

enju uses an sqlite3 database for persistence, to integrate into an existing db run all ```up.sql``` files in the ```migrations/*``` directories, or ```down.sql``` to add/remove tables.

# Modules
Modules are self contained bits of functionality that get triggered by mainly PRIVMSGs.

The list of modules is as follows:
* tell: tell another user something when they or the bot join a shared channel.
* url-info: reply to URLs with some metadata:
	* generic: `title - description` or `title` (build with `--no-default-features`)
	* google: `1: shortened_url [description]; …; 3: …`, .g to search
	* wolframalpha `result`, .wa to search (wa's API is garbage, so results may be garbage)
	* jisho: `1: kanji(kana) rarity [type: meanings]; …; 3: …` .jisho to search
	* youtube: `title [duration] (channel) views HD|SD [Region restricted|Ratings disabled]`
* weather: get weather information of a location
* choose: pick a random element of a shlex'ed list
* chantracker: comprehensive IRC channel management and protection
	* **Admin Management**: Account and hostmask-based permission system (.admin add/del/list/info)
	* **Ban Tracking**: Full ban/quiet/exempt/invite-exempt management with expiration (.b, .q, .e, .i, .ub, .uq, .ue, .ui)
	* **Query Commands**: Search and analyze bans (.info, .detail, .affect, .query, .pending, .check, .summary)
	* **Protection System**: Configurable flood, repeat, capslock, CTCP, hilight, and attack detection
	* **Features**: Duration parsing (1h30m), CIDR IPv4/IPv6 matching, automatic ban expiration, affected user tracking
	* **Log Channel**: Optional notification channel for all ban/kick/protection actions
	* See example_conf.toml for protection configuration options

## ChanTracker Commands

**Bootstrapping**: Global `owners` in config can be nicknames or account names (`$a:accountname`). They automatically have owner-level permissions and can add the first admins.

**Admin Commands** (requires owner/op permissions):
- `.admin add <channel> <nick|hostmask|$a:account> <level>` - Add admin (level: owner, op, protected)
- `.admin del <channel> <nick|hostmask|$a:account>` - Remove admin
- `.admin list [channel]` - List all admins
- `.admin info <channel> <nick|hostmask|$a:account>` - Show admin details

**Ban Management** (requires op permissions):
- `.b [channel] <mask>[,<mask>] [duration] <reason>` - Add ban
- `.ub [channel] <pattern>[,<pattern>]` - Remove ban
- `.q [channel] <mask>[,<mask>] [duration] <reason>` - Add quiet
- `.uq [channel] <pattern>[,<pattern>]` - Remove quiet
- `.e [channel] <mask>[,<mask>]` - Add ban exempt (permanent)
- `.ue [channel] <pattern>[,<pattern>]` - Remove ban exempt
- `.i [channel] <mask>[,<mask>]` - Add invite exempt (permanent)
- `.ui [channel] <pattern>[,<pattern>]` - Remove invite exempt

**Query Commands**:
- `.info <id>` - Show ban details by ID
- `.detail <id>` - Show ban with comments and history
- `.affect <id>` - Show users affected by ban
- `.query <pattern>` - Search bans by mask pattern
- `.pending [--mode=b|q|e|I] [--ids]` - List active/pending bans
- `.check [channel] <nick|hostmask>` - Check what bans match a user
- `.summary [channel]` - Show channel ban statistics

**Edit Commands** (requires op permissions):
- `.edit <id>[,<id>] <duration>` - Update ban expiration
- `.mark <id>[,<id>] <comment>` - Add comment to ban(s)

**Duration Format**: Combine units: `1y2w3d4h5m6s` (years, weeks, days, hours, minutes, seconds) or `-1` for permanent

**Mask Formats**:
- Hostmask: `nick!user@host` with wildcards `*` and `?`
- CIDR: `*!*@192.168.1.0/24` or `*!*@2001:db8::/32`
- Account: `$a:accountname` (when supported)

The list of planned modules is as follows:
* remind: let the bot remind you of something at some time
* vote: vote on something

If you have any ideas for more, feel free to open an issue.

# Contributing
All PRs welcome. Before you commit: format code with rustfmt-nightly, fix clippy warnings.

# Contributors

enju is based on the project named [parabot](https://github.com/ParadoxSpiral/parabot) by ParadoxSpiral.
But has been updated to have working modules and more stable database creation etc.
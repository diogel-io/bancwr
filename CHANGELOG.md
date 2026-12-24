# Changelog

## [0.3.0](https://github.com/diogel-io/bancwr/compare/v0.2.1...v0.3.0) (2026-12-24)


### Features

* **connections:** add a long-form posting preset for tokens ([f308242](https://github.com/diogel-io/bancwr/commit/f30824297d13f1f1b6ecb80cec8e245fb36bc0f3))
* **connections:** add a long-form posting preset for tokens ([8a67825](https://github.com/diogel-io/bancwr/commit/8a6782574d31a02d4ff6fe85c89887feaed2eb52))
* install and configure Bancwr with one command ([cb94e51](https://github.com/diogel-io/bancwr/commit/cb94e510f12b8c9fe917fdb465e9d0d0dddaf14d))
* install and configure Bancwr with one command ([471784a](https://github.com/diogel-io/bancwr/commit/471784a9f7c0e6b429ab3cc59a717e501fdefcae))
* **sign-in:** connect a remote signer by scanning a QR code ([c70580a](https://github.com/diogel-io/bancwr/commit/c70580a692cc017de6cb68bc46eabe59cf1ecbe0))
* **sign-in:** connect a remote signer by scanning a QR code ([0857955](https://github.com/diogel-io/bancwr/commit/085795528570c3f3066eac44cc6787320064957b))


### Bug Fixes

* say plainly when the image is too old for setup.sh ([097ac95](https://github.com/diogel-io/bancwr/commit/097ac954483cd4673c579edac6b0028e69dc163b))

## [0.2.1](https://github.com/diogel-io/bancwr/compare/v0.2.0...v0.2.1) (2026-12-11)


### Bug Fixes

* **backend:** apply the issuer rule once to connections already there ([1836da6](https://github.com/diogel-io/bancwr/commit/1836da63cea5d260161b980428dbf7698f54f568))
* **backend:** end what a member issued for others when they stop managing it ([20abc98](https://github.com/diogel-io/bancwr/commit/20abc981d9ef92f4714c5b15f21720359f29f915))
* **backend:** end what a member issued for others when they stop managing it ([2318685](https://github.com/diogel-io/bancwr/commit/2318685914a78c357fcddf09cba301293d366c9a))
* **backend:** issue member-proof challenges without storing them ([30dbaf1](https://github.com/diogel-io/bancwr/commit/30dbaf137ed12f985fb3d1abbb9f25a99a9e5e2a))
* **backend:** issue member-proof challenges without storing them ([699d3f9](https://github.com/diogel-io/bancwr/commit/699d3f9bc69b25b24919c77f36e9d6e197cc7f60))
* **backend:** limit how fast one app's requests are recorded as handled ([eff42cd](https://github.com/diogel-io/bancwr/commit/eff42cd17a9c7278bdfb18f6a5b65951b7571106))
* **backend:** limit how fast one app's requests are recorded as handled ([23af13a](https://github.com/diogel-io/bancwr/commit/23af13a1f23f1089f83d44aee24cc260df9172c6))
* **backend:** tighten member-proof redemption after review ([aadea95](https://github.com/diogel-io/bancwr/commit/aadea9557fc93f8e4718c93b9ed004f63f25a82f))
* **bunker:** count remembered sign-in events to the same limit ([e23e89b](https://github.com/diogel-io/bancwr/commit/e23e89ba8956c89f829bab1f766212ea5b602562))
* **bunker:** let one signed sign-in start one session ([bcce2db](https://github.com/diogel-io/bancwr/commit/bcce2dbc544f6ba9b8285b737f3f8f7210db340c))
* **bunker:** let one signed sign-in start one session ([de9ce63](https://github.com/diogel-io/bancwr/commit/de9ce63d766e2e7f618677b36c8739abb3f4a1c5))
* **bunker:** tighten sign-in challenge use and the per-app claim limit ([ecf0bd6](https://github.com/diogel-io/bancwr/commit/ecf0bd64d943fca640b5b1caefc4d8ef11fa5104))
* **bunker:** tighten sign-in challenge use and the per-app claim limit ([8a90cda](https://github.com/diogel-io/bancwr/commit/8a90cdae153175b1eced7a5cba93e35e3b803906))
* **connections:** check the issuer again when a connection is stored ([458c9bf](https://github.com/diogel-io/bancwr/commit/458c9bf8468d737aac8869eb223b6c19fc466dad))
* **connections:** check the issuer again when a connection is stored ([de93e97](https://github.com/diogel-io/bancwr/commit/de93e97db1acb4aa5da1e45b568269f2091cd6a0))

## [0.2.0](https://github.com/diogel-io/bancwr/compare/v0.1.1...v0.2.0) (2026-12-10)


### Features

* **approvals:** hold requests a connection isn't granted, for approval ([a9020ee](https://github.com/diogel-io/bancwr/commit/a9020ee011e366922cff79a6d14a27b4c5303219))
* **approvals:** hold requests a connection isn't granted, for approval ([174ea64](https://github.com/diogel-io/bancwr/commit/174ea648170663f73c685d63258b67b0a5dfd64e)), closes [#163](https://github.com/diogel-io/bancwr/issues/163)
* **approvals:** show held requests as they will be signed ([de7a57c](https://github.com/diogel-io/bancwr/commit/de7a57c1ddfecfd5161568120cffbf6c35a2323c))
* **approvals:** show held requests as they will be signed ([4ce9f11](https://github.com/diogel-io/bancwr/commit/4ce9f1115bedbca2449f92b20313681a8c11f73d)), closes [#156](https://github.com/diogel-io/bancwr/issues/156)
* **bunker:** check each member's own sign-in before trusting the console ([de1a98e](https://github.com/diogel-io/bancwr/commit/de1a98ebb8f4b7010e5a46bdffc4b47c9a63a36a))
* **connections:** connect apps from their nostrconnect:// codes ([0125164](https://github.com/diogel-io/bancwr/commit/0125164d9dbbe464394ee8c3d23a1533273c9234))
* **connections:** connect apps from their nostrconnect:// codes ([d5bef46](https://github.com/diogel-io/bancwr/commit/d5bef46938583265ebd61a75cd6a10de1da4159f)), closes [#148](https://github.com/diogel-io/bancwr/issues/148)
* **connections:** offer 1-hour and 8-hour connection lifetimes ([4dc3be9](https://github.com/diogel-io/bancwr/commit/4dc3be9280f8a1847b4688825d1f93b8556097b4))
* **connections:** offer 1-hour and 8-hour connection lifetimes ([fb50674](https://github.com/diogel-io/bancwr/commit/fb5067435afb9f5ae0d7b6754f77b18439c0f5dc)), closes [#149](https://github.com/diogel-io/bancwr/issues/149)
* **console:** a Departments page, and leads across the console ([c8706eb](https://github.com/diogel-io/bancwr/commit/c8706eba49d5afc866e5bb8e3e774075ab902088)), closes [#147](https://github.com/diogel-io/bancwr/issues/147)
* **console:** ask before refusing, and approve once or always ([de514eb](https://github.com/diogel-io/bancwr/commit/de514ebac42c241fcacc1a3a5df3b98183ceff56)), closes [#163](https://github.com/diogel-io/bancwr/issues/163)
* **departments:** departments with leads who manage them ([9dc72f7](https://github.com/diogel-io/bancwr/commit/9dc72f7467c8cecff6ee142298f5a31ed5092d92))
* **departments:** leads who manage their department's identity ([a614839](https://github.com/diogel-io/bancwr/commit/a61483992096c79e371254b06b46b1f987883144)), closes [#147](https://github.com/diogel-io/bancwr/issues/147)
* **identities:** create and retire identities from the console ([25c4b20](https://github.com/diogel-io/bancwr/commit/25c4b20443c2e1d20b6a136b41e2418c9f012067))
* **identities:** create and retire identities from the console ([66255f3](https://github.com/diogel-io/bancwr/commit/66255f3d8ed92c3fed140f6c7c41dc39601ad52b)), closes [#146](https://github.com/diogel-io/bancwr/issues/146)
* **identities:** edit each identity's profile, follows and relays ([16d038f](https://github.com/diogel-io/bancwr/commit/16d038f7dfb043f79ed1ec2c7ed29938599e4ec9))
* **identities:** edit each identity's profile, follows and relays ([6b1cd9d](https://github.com/diogel-io/bancwr/commit/6b1cd9da85fd447283f17d0ce3ba1d44977e9887)), closes [#150](https://github.com/diogel-io/bancwr/issues/150)
* **identities:** let a member keep their own key in the bunker ([569fc0f](https://github.com/diogel-io/bancwr/commit/569fc0f302a1c1cb26a67e3c96aecbb22004ea7a))
* **identities:** let a member keep their own key in the bunker ([51e2975](https://github.com/diogel-io/bancwr/commit/51e2975ba1e0ba8e3edb1f5e4c84433876297353))
* one console managing several bunkers ([bf3eabb](https://github.com/diogel-io/bancwr/commit/bf3eabbeda6944b54edfb3fa39b773b63eef1087))
* one console managing several bunkers ([7936adf](https://github.com/diogel-io/bancwr/commit/7936adfd68a97ab504c99f2bf779233319bbb16f))
* one console managing several bunkers, with member proof ([4bd37be](https://github.com/diogel-io/bancwr/commit/4bd37bec5d83a80a0cf51d7a7731239ef8534b2f))
* **relay:** check relay delivery and answer requests sent during a restart once ([e4a6340](https://github.com/diogel-io/bancwr/commit/e4a6340ce0e4f9c396b78d96df7f56faf6a22103))
* **relay:** check relay delivery and answer requests sent during a restart once ([261e3e1](https://github.com/diogel-io/bancwr/commit/261e3e10e89eb90cb91acf35df8ffad4c96bd752)), closes [#157](https://github.com/diogel-io/bancwr/issues/157)


### Bug Fixes

* **approvals:** hold a resent request for approval only once ([6653502](https://github.com/diogel-io/bancwr/commit/66535027c71705b30d4b203e881eb7fb8a0e003e))
* **approvals:** hold a resent request for approval only once ([2ecfeb6](https://github.com/diogel-io/bancwr/commit/2ecfeb6cb713da63806fbf06111889174c3cd5ec)), closes [#155](https://github.com/diogel-io/bancwr/issues/155)
* **approvals:** keep a request's id reserved while it is decided ([0fb39e9](https://github.com/diogel-io/bancwr/commit/0fb39e92b1f533c2d393fc0db5ab8ffdacd7b941))
* **approvals:** restore a request taken for a decision past a resend ([279b897](https://github.com/diogel-io/bancwr/commit/279b897236853a06a1a7c3295c30587682001111))
* **bancwr:** address the departments review and the SSR lead check ([#147](https://github.com/diogel-io/bancwr/issues/147)) ([ad2ec18](https://github.com/diogel-io/bancwr/commit/ad2ec1889a5bea0ff69666a51e8e9cdfe1fadcda))
* **bancwr:** decide registrations and renames in their transactions ([#147](https://github.com/diogel-io/bancwr/issues/147)) ([5dcffa0](https://github.com/diogel-io/bancwr/commit/5dcffa0f67edf0964f62f71f5672c6dca00e8006))
* **departments:** keep grants deciding after the last lead steps down ([be8dc65](https://github.com/diogel-io/bancwr/commit/be8dc65af02e70fa4fa321d6ba47c08b4d5eb9d3)), closes [#147](https://github.com/diogel-io/bancwr/issues/147)
* **e2e:** keep one checkout's stacks apart and tighten the port check ([5b0b19e](https://github.com/diogel-io/bancwr/commit/5b0b19e94578f154c5595b06c47f3e3de3b2a443)), closes [#176](https://github.com/diogel-io/bancwr/issues/176)
* **e2e:** stop a pre-[#176](https://github.com/diogel-io/bancwr/issues/176) stack with its volumes and orphans ([6ae1cec](https://github.com/diogel-io/bancwr/commit/6ae1cec074bc9265cc34c834238624d4a03c28ec))
* **identities:** address review of the identity editing pages ([02a7253](https://github.com/diogel-io/bancwr/commit/02a7253010f199916853ea7b532b862bed9d9029)), closes [#150](https://github.com/diogel-io/bancwr/issues/150)
* **identities:** address review on a member's own key ([de7bb6a](https://github.com/diogel-io/bancwr/commit/de7bb6acb4ba24eb6921b379a4d82e0cdf896958))
* **identities:** give each identity's editing pages a route of their own ([84f730e](https://github.com/diogel-io/bancwr/commit/84f730ebcb6a1b7603b20a217d2b233d5992a0ae))
* **identities:** give each identity's editing pages a route of their own ([ece0f4d](https://github.com/diogel-io/bancwr/commit/ece0f4df75354cc865e9a680ee16a42382030b81))
* **identities:** keep a member's own key out of everyone else's hands ([603408a](https://github.com/diogel-io/bancwr/commit/603408afd1d0929fb917c7876ab6e0ecb78aa10b))
* **identities:** read --admin-only only as a bare flag, and say who decides ([e6bcb6c](https://github.com/diogel-io/bancwr/commit/e6bcb6c726d218509d7dc810ea414f045e40a71f)), closes [#138](https://github.com/diogel-io/bancwr/issues/138)
* **identities:** read --label with its value before --owner ([6771614](https://github.com/diogel-io/bancwr/commit/6771614ddd2d63117d1a80b9d394067cc68afc12))
* **identities:** refuse out-of-range created_at without overflowing ([6a74028](https://github.com/diogel-io/bancwr/commit/6a7402840c6f2c19dbde0341e40a6311174b84b0))
* **identities:** refuse out-of-range created_at without overflowing ([c0c6de8](https://github.com/diogel-io/bancwr/commit/c0c6de83750c67a2405f500acf9c6f0e4685269a)), closes [#161](https://github.com/diogel-io/bancwr/issues/161)
* **relay:** address the review of the delivery checks and replay guard ([d429b54](https://github.com/diogel-io/bancwr/commit/d429b5470db2be41c913f83ee09b151618b1635f)), closes [#157](https://github.com/diogel-io/bancwr/issues/157)

## [0.1.1](https://github.com/diogel-io/bancwr/compare/v0.1.0...v0.1.1) (2026-11-25)


### Bug Fixes

* **connections:** let a signer issue, list and revoke their own connection tokens ([3368cea](https://github.com/diogel-io/bancwr/commit/3368ceaec09f101ec7002b2058e9a425e0b36c79))
* **connections:** let a signer issue, list and revoke their own connection tokens ([062d1a7](https://github.com/diogel-io/bancwr/commit/062d1a7baf4fd7aa2a26565bff36583940da2c4f)), closes [#142](https://github.com/diogel-io/bancwr/issues/142)
* **connections:** show which identity a connection token signs as ([3ace473](https://github.com/diogel-io/bancwr/commit/3ace473bf533260413a7c5b3ccaac291e933d462))
* **connections:** show which identity a connection token signs as ([780506c](https://github.com/diogel-io/bancwr/commit/780506c12085cb6e9a3e2d2373b055330747ff96)), closes [#137](https://github.com/diogel-io/bancwr/issues/137)
* **roles:** remove the Viewer role ([b3e09da](https://github.com/diogel-io/bancwr/commit/b3e09da3eb14e1d851e55c4ccc4d408ba9eb0c5d))
* **roles:** remove the Viewer role ([131e793](https://github.com/diogel-io/bancwr/commit/131e793621a07ba256f62a3027b73cfdd20b863f)), closes [#143](https://github.com/diogel-io/bancwr/issues/143)
* **ui:** show the bunker's reason when it refuses a token or an approval ([d429d88](https://github.com/diogel-io/bancwr/commit/d429d881a8832f5bb389146c24557014380e66a0))
* **ui:** show the bunker's reason when it refuses a token or an approval ([c7f20e1](https://github.com/diogel-io/bancwr/commit/c7f20e1f0ca15964d3319b9671df209a9b446c7f))


### Miscellaneous Chores

* release 0.1.1 ([ec34cbc](https://github.com/diogel-io/bancwr/commit/ec34cbce1fbbad5767b2079effcdba7906ade1a2))

## 0.1.0 (2026-11-18)


### ⚠ BREAKING CHANGES

* **backend:** the bunker no longer starts from BUNKER_NSEC or BUNKER_NSEC_FILE. Run `bunker import-key` once with BANCWR_ROOT_KEY_FILE set, then remove the plain key; see docs/operating.md. Until then the bunker runs locked and signs nothing.

### Features

* authenticate and role-gate the bunker API ([b892ae2](https://github.com/diogel-io/bancwr/commit/b892ae26cb3d6cdf3259fe9e31c55cb6f43e44dd))
* authenticate and role-gate the bunker API ([d4c866c](https://github.com/diogel-io/bancwr/commit/d4c866cdb9cb856b568a198d22044dbd84684db7)), closes [#25](https://github.com/diogel-io/bancwr/issues/25)
* back up and restore the bunker ([6ef72ae](https://github.com/diogel-io/bancwr/commit/6ef72ae2c360d2248a428af68cf0d1ffaab32385))
* **backend:** back up and restore the bunker ([b3fd316](https://github.com/diogel-io/bancwr/commit/b3fd3167a81b255192ba9a03ba1b6de0405f7b14)), closes [#95](https://github.com/diogel-io/bancwr/issues/95)
* **backend:** encrypt the bunker key at rest ([fb5efc5](https://github.com/diogel-io/bancwr/commit/fb5efc59388976238d44e2b45fa7096d1de81620)), closes [#94](https://github.com/diogel-io/bancwr/issues/94)
* **backend:** let an administrator change a member's role ([71a6609](https://github.com/diogel-io/bancwr/commit/71a6609ad65e17da6f584d75a2a394d9dd567c88)), closes [#99](https://github.com/diogel-io/bancwr/issues/99)
* **backend:** let NIP-46 connections expire ([e5a6b7e](https://github.com/diogel-io/bancwr/commit/e5a6b7e4120fbef07e235e153bbb6562c71eb4dc))
* **backend:** rate limit NIP-46 signing per connection ([bb639e9](https://github.com/diogel-io/bancwr/commit/bb639e939e97e143ad508f4d1ecb28bebefb8fac))
* **backend:** rate limit NIP-46 signing per connection ([20ea1fd](https://github.com/diogel-io/bancwr/commit/20ea1fdae2fcbbaa3862e1d93e09852c523106bc))
* **backend:** record audit events, page and export the log, and apply a retention policy ([246a260](https://github.com/diogel-io/bancwr/commit/246a26028d9077e17a5fe36469085695021bc7fe)), closes [#96](https://github.com/diogel-io/bancwr/issues/96)
* **backend:** support NIP-44 and NIP-04 encrypt and decrypt over NIP-46 ([e229e17](https://github.com/diogel-io/bancwr/commit/e229e1710bd361f70ef1afd9ad5e8fc66fd9b583))
* change a member's role without removing them ([b4f8701](https://github.com/diogel-io/bancwr/commit/b4f8701e033dbe5ae0ff9b927623feac5e4ce9d7))
* export signing logs and apply a retention policy ([5852f39](https://github.com/diogel-io/bancwr/commit/5852f396961a0447ddaf6402aec8ae3571577b00))
* **frontend:** add Vite dependency optimization configuration ([96ea651](https://github.com/diogel-io/bancwr/commit/96ea651e321b0bb7b2c9a73883b5c42f45b2fa44))
* **frontend:** apply Diogel corporate styles and logo ([f40efc2](https://github.com/diogel-io/bancwr/commit/f40efc21a0f48cbb1e291a186dca626ba03d61e4))
* **frontend:** change a member's role from the team page ([82d87f4](https://github.com/diogel-io/bancwr/commit/82d87f400993c5f33115c6bca4d58772b60172ce)), closes [#99](https://github.com/diogel-io/bancwr/issues/99)
* **frontend:** edit your own Nostr profile, signed by your own signer ([fecef76](https://github.com/diogel-io/bancwr/commit/fecef768ef266e1bfc3ae6a0b03d5dd022373773))
* **frontend:** edit your own Nostr profile, signed by your own signer ([19cb901](https://github.com/diogel-io/bancwr/commit/19cb9017f2340cf985efac3f9161ae0eb7b05d49)), closes [#30](https://github.com/diogel-io/bancwr/issues/30)
* **frontend:** grant encryption methods when issuing a connection token ([7036cd5](https://github.com/diogel-io/bancwr/commit/7036cd5d7168fd44d9a10e5f7a01672003e6332e))
* **frontend:** keep sign-in sessions on disk across a restart ([5a2a739](https://github.com/diogel-io/bancwr/commit/5a2a739c70c6b9a4e13e817c48f21905d2a2d16a))
* **frontend:** manage your own follow list, without losing a follow ([793749d](https://github.com/diogel-io/bancwr/commit/793749d9e5a9a0c6a63dd74e4e6ee41767de0be4))
* **frontend:** manage your own follow list, without losing a follow ([de642be](https://github.com/diogel-io/bancwr/commit/de642be4502358bbe3c1276f25ec049899976a08)), closes [#32](https://github.com/diogel-io/bancwr/issues/32)
* **frontend:** manage your own relay list, with the follow list's guards ([a3beb1d](https://github.com/diogel-io/bancwr/commit/a3beb1d9e0280d06d8b87f12a36a38d59b3e73ea))
* **frontend:** manage your own relay list, with the follow list's guards ([9a9fd18](https://github.com/diogel-io/bancwr/commit/9a9fd189aace70316c9895ddfd86a8861b2b2e26)), closes [#33](https://github.com/diogel-io/bancwr/issues/33)
* **frontend:** move the shell to the Nuxt UI dashboard layout ([76aac30](https://github.com/diogel-io/bancwr/commit/76aac30936bc681c6c063369be622e9a0842ea47))
* **frontend:** move to the Nuxt UI dashboard layout ([abbeee7](https://github.com/diogel-io/bancwr/commit/abbeee7de5fd8611cd7b23ebc77df71d6363d15c))
* **frontend:** page the log, export it, and set log retention ([aca841a](https://github.com/diogel-io/bancwr/commit/aca841a8b21e9ef4b6707050b439297fc2d2494c)), closes [#96](https://github.com/diogel-io/bancwr/issues/96)
* **frontend:** replace the placeholder logo with the Diogel mark ([2297440](https://github.com/diogel-io/bancwr/commit/22974401ecdfeab3333c13795bb5c8d7d962641c))
* **frontend:** set a connection lifetime and show when connections end ([08bdadc](https://github.com/diogel-io/bancwr/commit/08bdadc428f9c95a3e23e835ab0f4ab5c7aecd83))
* **frontend:** ship the Diogel mark as the favicon ([5e6e4bd](https://github.com/diogel-io/bancwr/commit/5e6e4bd5a0a7f8d8b869b3e98f17dacf1b0dee7b))
* **frontend:** ship the Diogel mark as the favicon ([a340685](https://github.com/diogel-io/bancwr/commit/a34068555d4602a54a1303c7a6d3594764f44148))
* **frontend:** show bunker health in a shared navbar on every page ([c03d733](https://github.com/diogel-io/bancwr/commit/c03d7335de963299ad79ac2e93355f3033608333))
* **frontend:** show bunker health in a shared navbar on every page ([38fde17](https://github.com/diogel-io/bancwr/commit/38fde1735a5ea73396a6f5a3b80ef838132a7e5d)), closes [#28](https://github.com/diogel-io/bancwr/issues/28)
* **frontend:** show each role only the pages it may open ([ec6742c](https://github.com/diogel-io/bancwr/commit/ec6742c32670b0f5e5de91c71d6a7d9763fd7c96))
* **frontend:** show each role only the pages it may open ([0c5c340](https://github.com/diogel-io/bancwr/commit/0c5c340ee338612a3eb1c24603d859f0309bb163))
* **frontend:** show one version under the name in the sidebar header ([ce61d7b](https://github.com/diogel-io/bancwr/commit/ce61d7b0468bf5fb772eaa869efd1b263e668c22))
* **frontend:** show one version under the name in the sidebar header ([16465bb](https://github.com/diogel-io/bancwr/commit/16465bb1b9477ae7b72bd19de35c1fcfb46b9a3d)), closes [#124](https://github.com/diogel-io/bancwr/issues/124)
* **frontend:** show that the bunker key is encrypted at rest ([93b6cb9](https://github.com/diogel-io/bancwr/commit/93b6cb99a222eb3a587e9f4b952b87d227175fb1)), closes [#94](https://github.com/diogel-io/bancwr/issues/94)
* **frontend:** show the bunker metrics on the dashboard ([1fa3be8](https://github.com/diogel-io/bancwr/commit/1fa3be8ad29b8c39437030ebab2dd18b5934f0c5))
* **frontend:** show the signed-in key's avatar and name in the sidebar footer ([8a0b483](https://github.com/diogel-io/bancwr/commit/8a0b48317f3fee0523a8c40d231939913949352f))
* **frontend:** show the signed-in key's avatar and name in the sidebar footer ([872e5fe](https://github.com/diogel-io/bancwr/commit/872e5fe8815a223152a4258a8b36395bb5af520b)), closes [#72](https://github.com/diogel-io/bancwr/issues/72)
* **frontend:** theme the UI with the Diogel palette ([1118a0d](https://github.com/diogel-io/bancwr/commit/1118a0dbef04e4d08d90c5fbdb82d9252d71d68a))
* hold chosen event kinds for an administrator's approval ([21a0220](https://github.com/diogel-io/bancwr/commit/21a0220d18403757f776609fd40f7492e65dd96f))
* hold chosen event kinds for an administrator's approval ([c08c1f2](https://github.com/diogel-io/bancwr/commit/c08c1f2cc88775f536be7a904674e07a61f8a103))
* hold more than one signing identity in one bunker ([43dbaaa](https://github.com/diogel-io/bancwr/commit/43dbaaaacc681e79e3411dc13b5d82605ff7f9da))
* hold more than one signing identity in one bunker ([aa5b28d](https://github.com/diogel-io/bancwr/commit/aa5b28d07205add54771baa6bb86e1dc06acf0cb))
* keep sign-in sessions across a frontend restart ([903401a](https://github.com/diogel-io/bancwr/commit/903401adb1fbf27afd30bd217f738f5f03a14ac9))
* let administrators choose the bunker's relays in the console ([233f4dd](https://github.com/diogel-io/bancwr/commit/233f4ddde9b1b1aa2309c7f70e5bb50bab71ea02))
* let administrators choose the bunker's relays in the console ([6df5b20](https://github.com/diogel-io/bancwr/commit/6df5b208ae5d06c7ebea727b4a34a32a67e4ca6b)), closes [#78](https://github.com/diogel-io/bancwr/issues/78)
* let connections expire ([4213e1b](https://github.com/diogel-io/bancwr/commit/4213e1bc01602358b33f8c357f65785c88cdeca7))
* make the vault key registry the access-control record ([d0de9b2](https://github.com/diogel-io/bancwr/commit/d0de9b292de362d571a15012ae53d65a14342527))
* make the vault key registry the access-control record ([e2ec3f1](https://github.com/diogel-io/bancwr/commit/e2ec3f18b4f88109e8a6356a434d08fe6b974783)), closes [#24](https://github.com/diogel-io/bancwr/issues/24)
* mount the backup passphrase and name restored connections ([e8fcc7a](https://github.com/diogel-io/bancwr/commit/e8fcc7a581c7b64b3cf489107920a34ec891a2ba)), closes [#95](https://github.com/diogel-io/bancwr/issues/95)
* replace the roles with admin, signer and viewer ([1237c01](https://github.com/diogel-io/bancwr/commit/1237c0111326d04834da3cf84b49f765e23d8a3c))
* replace the roles with admin, signer and viewer ([be04c6f](https://github.com/diogel-io/bancwr/commit/be04c6fd90a42fb6f5492a7ebcaa04e64c94eb4d)), closes [#77](https://github.com/diogel-io/bancwr/issues/77)
* report real bunker health, including a degraded state ([e5e74bd](https://github.com/diogel-io/bancwr/commit/e5e74bd81bae47890fb992353a624994e0b90a64))
* report real bunker health, including a degraded state ([4e9ba8e](https://github.com/diogel-io/bancwr/commit/4e9ba8eafaeb50d75d0b7b358571e74dd48ff751)), closes [#27](https://github.com/diogel-io/bancwr/issues/27)
* report the running Bancwr version ([c41e7d5](https://github.com/diogel-io/bancwr/commit/c41e7d51813ca7396779a855a1a42e992ea0bff1))
* report the running Bancwr version ([71e5439](https://github.com/diogel-io/bancwr/commit/71e5439393e31fbb3285505064b0079ad52171dc)), closes [#35](https://github.com/diogel-io/bancwr/issues/35)
* say how the first administrator is set when a bunker has none ([87e57d1](https://github.com/diogel-io/bancwr/commit/87e57d17d3629c0d421205b8af60a4e79dd96a7e))
* say how the first administrator is set when a bunker has none ([d26548e](https://github.com/diogel-io/bancwr/commit/d26548e42b8d15cfc0c3a606f6734842da6c7ed3)), closes [#74](https://github.com/diogel-io/bancwr/issues/74)
* show the apps connected for you, and let you revoke them ([b42522e](https://github.com/diogel-io/bancwr/commit/b42522e36f88e612cd9cf3da81aa018d99296b62))
* show the apps connected for you, and let you revoke them ([0c1c124](https://github.com/diogel-io/bancwr/commit/0c1c124dae58c0e5a7516cc0121be7ae5bf359cf)), closes [#31](https://github.com/diogel-io/bancwr/issues/31)
* sign in to the administration UI with NIP-07 or NIP-46 ([181447f](https://github.com/diogel-io/bancwr/commit/181447fcc6dec46a1d64b282c913c1d9f71eee86))
* sign in to the administration UI with NIP-07 or NIP-46 ([7b156ef](https://github.com/diogel-io/bancwr/commit/7b156efa2dff2e8c0cc7c9a4db50327c927977a1)), closes [#11](https://github.com/diogel-io/bancwr/issues/11)
* support NIP-44 and NIP-04 encrypt and decrypt over NIP-46 ([7dfb37c](https://github.com/diogel-io/bancwr/commit/7dfb37c3af9ace36ed157baf64ed30a9734889e3))


### Bug Fixes

* add build deps to chef stage for sccache install ([f84b26c](https://github.com/diogel-io/bancwr/commit/f84b26cb1c3b49fc8777837e3719028c9de2c9d8))
* add missing build deps to chef stage ([96e724d](https://github.com/diogel-io/bancwr/commit/96e724da26f51e039be3d36028d20ca9d65c4a33))
* **auth:** refuse proxy requests signed before the bunker started ([956f728](https://github.com/diogel-io/bancwr/commit/956f7283b1406d3dfa7ea308b10bc26fd09f5f99))
* **auth:** sign the proxied body and accept each request once ([020ed7c](https://github.com/diogel-io/bancwr/commit/020ed7c56d574403613dc46e2c14f52477a8aa43))
* **auth:** sign the proxied body and accept each request once ([99316cc](https://github.com/diogel-io/bancwr/commit/99316ccc8e537bd0ad5458fad31c7315e7ec99f8))
* **backend:** indent numbered doc-comment continuations for clippy ([6ce7b70](https://github.com/diogel-io/bancwr/commit/6ce7b70d27841935e84dd7b8b2c9bab35f9d5c8b))
* **backend:** indent numbered doc-comment continuations for clippy ([188b663](https://github.com/diogel-io/bancwr/commit/188b6632862abe385e12c6af6ee357962fc40b11))
* **backup:** authenticate backups under the root credential and refuse triggers and views ([209fa7b](https://github.com/diogel-io/bancwr/commit/209fa7bfdf9924b1e3e9679df0a3c27ba1f53210))
* **backup:** revoke access in the staged copy before a restore places it ([08cf817](https://github.com/diogel-io/bancwr/commit/08cf817c2354da7202dbe0a2d60ca245c550234b))
* close the NIP-46 signer to issued tokens, and make it interoperate ([4703451](https://github.com/diogel-io/bancwr/commit/4703451a69e905d3196d6b2bd4afdf14c629cc2d))
* close the NIP-46 signer to issued tokens, and make it interoperate ([e14fac5](https://github.com/diogel-io/bancwr/commit/e14fac5b46ca8bf5270e0466eed9f49b61a88204)), closes [#53](https://github.com/diogel-io/bancwr/issues/53) [#52](https://github.com/diogel-io/bancwr/issues/52)
* **deps:** bump vue to 3.5.42 for GHSA-g2v6-rqmx-r4w6 ([7e4a6fa](https://github.com/diogel-io/bancwr/commit/7e4a6facac8926c9e8d3a4980d2a9fe9007eafc5))
* **frontend:** accept changes only from the console's own origin, and bodies only as JSON ([59a6102](https://github.com/diogel-io/bancwr/commit/59a610246223a1b59f303ebd9218d3b5abff1b15))
* **frontend:** accept changes only from the console's own origin, and bodies only as JSON ([98eee53](https://github.com/diogel-io/bancwr/commit/98eee53a30be19b761a7a29e9e00e5d936ad2e25))
* **frontend:** confirm the signer's key before signing in ([b89c7a3](https://github.com/diogel-io/bancwr/commit/b89c7a3cebcc3758866b3ac1441cac43a3ca6d92))
* **frontend:** confirm the signer's key before signing in ([c9fa360](https://github.com/diogel-io/bancwr/commit/c9fa360e4e18aebeb01f52fc1296bbe70e877818)), closes [#70](https://github.com/diogel-io/bancwr/issues/70)
* **frontend:** find profiles held only by indexer relays, and never create one blindly ([de71957](https://github.com/diogel-io/bancwr/commit/de71957dd1d5d9d3a0d68e571b4fc652c63b1ae6))
* **frontend:** find profiles held only by indexer relays, and never create one blindly ([05d79c3](https://github.com/diogel-io/bancwr/commit/05d79c3220cd4edbf0be59a1a523b377c60b618c)), closes [#62](https://github.com/diogel-io/bancwr/issues/62)
* **frontend:** give the team and issue-token fields explicit ids ([f25ec8d](https://github.com/diogel-io/bancwr/commit/f25ec8df8c2cf9d2e86deb64845855bfe582f9cb))
* **frontend:** make lint and typecheck pass, and gate them in CI ([0e19255](https://github.com/diogel-io/bancwr/commit/0e19255d4986077bcf9269dffefbdf762ec9d611))
* **frontend:** make lint and typecheck pass, and gate them in CI ([8711d80](https://github.com/diogel-io/bancwr/commit/8711d8031eb053a1a2d64994969d799eb5c586d1)), closes [#37](https://github.com/diogel-io/bancwr/issues/37)
* **frontend:** refuse cookie-bearing changes without an origin, and check bodies in the proxy ([7cbe86d](https://github.com/diogel-io/bancwr/commit/7cbe86ddb285c878e13a1ffdc1da4856242fed64))
* **frontend:** show the header logo at Porwr's size ([a0a7256](https://github.com/diogel-io/bancwr/commit/a0a7256f358df19bd120f0a9f2d9126ecdce03b0))
* **frontend:** show the header logo at Porwr's size ([bfba8fc](https://github.com/diogel-io/bancwr/commit/bfba8fc5384be2b8569f55715756699aa87131fc)), closes [#124](https://github.com/diogel-io/bancwr/issues/124)
* **frontend:** stop useNip07 polling after unmount ([0e1b400](https://github.com/diogel-io/bancwr/commit/0e1b4002542537c1023ec7ad9fa68f655a335ec1))
* **frontend:** stop useNip07 polling after unmount ([7e2449c](https://github.com/diogel-io/bancwr/commit/7e2449ccaca090db76e1830e8caa7210a93f8e88))
* **frontend:** tell no third-party host which Bancwr is calling ([f319bc2](https://github.com/diogel-io/bancwr/commit/f319bc28f0a08dea0b421b6b37d2c96eb98e35b5))
* **frontend:** tell no third-party host which Bancwr is calling ([18aa614](https://github.com/diogel-io/bancwr/commit/18aa614190ea1d0e36c8d8ac1dd4baf028323a2b)), closes [#75](https://github.com/diogel-io/bancwr/issues/75)
* **frontend:** use a rel value the link types accept ([da9dde0](https://github.com/diogel-io/bancwr/commit/da9dde0371eb262f4f5c141a6d7e3ee4bb69d3ea))
* give the proxy the variable it reads, and stop it calling itself ([cc0040e](https://github.com/diogel-io/bancwr/commit/cc0040eb4d6a2b7947ed937069e472687f70d0ac))
* give the proxy the variable it reads, and stop it calling itself ([26d9632](https://github.com/diogel-io/bancwr/commit/26d9632efa9dda4e849baae4d03327e1fbc0dbe5)), closes [#20](https://github.com/diogel-io/bancwr/issues/20)
* make :latest exist and point image references at diogel-io ([0c35297](https://github.com/diogel-io/bancwr/commit/0c35297402c02a5f6dcff91d0ba4575d8e046407))
* make removing a team member work ([da567f7](https://github.com/diogel-io/bancwr/commit/da567f7ec7758d6aabefbb5b6d7750546c95c6ce))
* make removing a team member work ([fd27e6c](https://github.com/diogel-io/bancwr/commit/fd27e6c285bf5fbc0053492738cfdc59dae90394)), closes [#43](https://github.com/diogel-io/bancwr/issues/43)
* make the Config page read-only and stop storing keys in SQLite ([b600b21](https://github.com/diogel-io/bancwr/commit/b600b21f71b8e66f5c3fe029fdffbb089a7c7dd5))
* make the Config page read-only and stop storing keys in SQLite ([7fe3949](https://github.com/diogel-io/bancwr/commit/7fe39493b8dc1e8ac884929851bde6ff491e58d8)), closes [#42](https://github.com/diogel-io/bancwr/issues/42)
* name the member a signature was for in the signing log ([bb156f8](https://github.com/diogel-io/bancwr/commit/bb156f82a2536836a9d0082f1c9bcfeaedb9f836))
* name the member a signature was for in the signing log ([495a85b](https://github.com/diogel-io/bancwr/commit/495a85b2d10d5983f34311d22085f60b9339f608))
* **nip46:** count apps with a connection as known senders ([c9b6f65](https://github.com/diogel-io/bancwr/commit/c9b6f652091b507e9b1f7f88b17a8fdf87a0eef3))
* **nip46:** count apps with a connection as known senders ([d38b136](https://github.com/diogel-io/bancwr/commit/d38b1362681bc255946731bac049cf0ad8db7bbc))
* **nip46:** limit the new senders recorded each hour ([80689cd](https://github.com/diogel-io/bancwr/commit/80689cde39a90670991e8e94b0fe4eeed67163d5))
* **nip46:** never decrypt a NIP-46 request or response ([5c49bd8](https://github.com/diogel-io/bancwr/commit/5c49bd884ab8e7270342341e0eb5bb4b5eed7fd5))
* **nip46:** refuse any NIP-46 sender as an encryption peer, and use up a refused token ([17a6951](https://github.com/diogel-io/bancwr/commit/17a6951cb4209052ed5bc9dbfa49148fc8569e50))
* **nip46:** refuse NIP-46 senders as encryption peers, use up refused tokens, never decrypt NIP-46 messages ([670b8ed](https://github.com/diogel-io/bancwr/commit/670b8ed07319e09bac7d205361c2a3c56afcf997))
* pass the NIP-46 settings through compose.yaml ([2d7d2d2](https://github.com/diogel-io/bancwr/commit/2d7d2d241647dc0545b803f95a57bc86df9964a3))
* pass the NIP-46 settings through compose.yaml ([0e3337b](https://github.com/diogel-io/bancwr/commit/0e3337b3fdac200c41d51e237ed1148cd1322151)), closes [#83](https://github.com/diogel-io/bancwr/issues/83)
* point repository links at diogel-io/bancwr ([e2200e1](https://github.com/diogel-io/bancwr/commit/e2200e15a54f93f2a38998c5f2df175aae3d8bcc))
* point repository links at diogel-io/bancwr ([172c5af](https://github.com/diogel-io/bancwr/commit/172c5af6c0c66d3e518eb12d0da76b80ab61427c))
* rebuild both images on distroless and gate releases on a vulnerability scan ([c38f8c0](https://github.com/diogel-io/bancwr/commit/c38f8c048b07727837ff74211ffe42826b0b0e0b))
* rebuild both images on distroless and gate releases on a vulnerability scan ([7c68872](https://github.com/diogel-io/bancwr/commit/7c68872cabc89a1a50da2b6376f984c9aaea8514)), closes [#16](https://github.com/diogel-io/bancwr/issues/16)
* **release:** pin image attestation checks to the signing identity ([0dbb4a3](https://github.com/diogel-io/bancwr/commit/0dbb4a36c650661cce18e0cfea363cf4053b6f60))
* **release:** pin image attestation checks to the signing identity ([05df5a8](https://github.com/diogel-io/bancwr/commit/05df5a8b4db1c7ff1c2251a4a35f07428f743134))
* replace unpushable image scan with filesystem scan in CI Trivy step ([e666e88](https://github.com/diogel-io/bancwr/commit/e666e881a65041889c3ed59ec5c83f5001b09936))
* revert to simpler cargo-chef setup with proper caching ([5488658](https://github.com/diogel-io/bancwr/commit/548865824b6dd596aaa83fce4c8f8b403f7a5ae9))
* simplify cache configuration for GitHub Actions ([733c6b2](https://github.com/diogel-io/bancwr/commit/733c6b2016788a66ddfb6bb8eb2469ed3889966e))


### Performance Improvements

* optimize Docker build for faster CI ([a6cd5c7](https://github.com/diogel-io/bancwr/commit/a6cd5c78067bdd094a2baa9c83290e87280bd3f2))
* use pre-built DuckDB library instead of compiling from source ([fb0360d](https://github.com/diogel-io/bancwr/commit/fb0360d5776f262b7ca8a13d5b8c7fb867aa3b9f))


### Continuous Integration

* cut releases from a release-please release PR ([de27a50](https://github.com/diogel-io/bancwr/commit/de27a5029610f49828135bb1ac9df86ba3556012))

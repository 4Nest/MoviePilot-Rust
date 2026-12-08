"""验证 Rust MetaInfo 入口对内容变体、自定义识别词预检、4 位年份季号及红队回归修复的原生支持。"""

import unittest

import moviepilot_rust

from tests.metainfo.options import build_options


class TestContentVariantAndYearSeason(unittest.TestCase):
    """验证内容变体识别、误判防护、反解析、自定义规则、字面量预检与红队 P0/P1 修复。"""

    def test_builtin_variety_variants_and_tight_adjacent_forms(self):
        cases = [
            # 正片与常规英文变体
            ("奔跑吧.Keep.Running.S10E01.2026.2160p.WEB-DL.H265.DDP2.0-ADWeb.mkv", None),
            ("奔跑吧.加更.Keep.Running.S10E01.Plus.2026.2160p.WEB-DL.H265.DDP2.0-ADWeb.mkv", "Plus"),
            ("奔跑吧.纯享.Keep.Running.S10E01.Pure.2026.2160p.WEB-DL.H265.DDP2.0-ADWeb.mkv", "Pure"),
            ("奔跑吧.跑男的料.Keep.Running.S10E01.Extra.2026.2160p.WEB-DL.H265.DDP2.0-ADWeb.mkv", "Extra"),
            (
                "音乐缘计划.歌手集结.Melody.Journey.S03E03.Gathering.2026.2160p.iQIYI.WEB-DL.H265.DDP2.0-ADWeb.mkv",
                "Gathering",
            ),
            ("Call Me By Fire S06E06 Viewing Room 2026 2160p WEB-DL H.265 AAC 2.0-ADWeb", "ViewingRoom"),
            ("Call Me By Fire 2026 S06E14 Warm-Up 2160p WEB-DL H.265 AAC 2.0-ADWeb", "WarmUp"),
            # 紧贴无空格写法（不得吞掉变体词首字母，含紧贴自由槽位）
            ("后会友期抢鲜.I.Miss.You.S01E04Preview.2026.1080p.MGTV.WEB-DL.H265.AAC-ADWeb.mkv", "Preview"),
            ("Show.Name.S01E12Plus.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv", "Plus"),
            ("Show.Name.S01E08Immersive.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv", "Immersive"),
            ("Show.Name.S08E05Extra.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv", "Extra"),
            ("Show.Name.S02E05VIP.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv", "VIP"),
            ("Show.Name.S03E01Documentary.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv", "Documentary"),
            ("Up All Friday Night S01E22Friend Night 2026 2160p WEB-DL H265 AAC-ADWeb", "FriendNight"),
            # 季集前多词短语与独立 Bonus Disc
            (
                "[20261023][后会友期 加更版 第01期].I.Miss.You.Extra.Version.2026.S01E01.2160p.WEB-DL.H264.AAC-UBWEB.mp4",
                "Plus",
            ),
            ("Show.Backstage.Tour.S01E01.2026.2160p.WEB-DL-ADWeb.mkv", "Backstage"),
            ("Show.First.Look.S01E01.2026.2160p.WEB-DL-ADWeb.mkv", "FirstLook"),
            ("Show.Side.Story.S01E01.2026.2160p.WEB-DL-ADWeb.mkv", "SideStory"),
            ("Black Hawk Down Bonus Disc 2001 480i DVD MPEG-2-GROUP", "Extra"),
            # 拆细后的独立标签规范映射
            ("Show.S01E02.Bonus.2026.2160p.WEB-DL.mkv", "Bonus"),
            ("Show.S01E02.SVIP.2026.2160p.WEB-DL.mkv", "VIP"),
            ("Show.S01E02.Member.2026.1080p.MGTV.mkv", "VIP"),
            ("Show.S01E02.Opening.2026.1080p.WEB-DL.mkv", "Opening"),
            ("Show.S01E02.Peek.2026.1080p.WEB-DL.mkv", "Peek"),
            ("Show.S01E02.Fancam.2026.2160p.iQIYI.mkv", "Pure"),
            ("Show.S01E02.Watch.2026.2160p.WEB-DL.mkv", "ViewingRoom"),
            ("My Little One S05E03 Binge 2026 2160p WEB-DL H265-ADWeb", "Binge"),
            ("Show.S01E02.Planning.2026.1080p.WEB-DL.mkv", "Planning"),
            ("Show.S01E02.Program.2026.1080p.WEB-DL.mkv", "Program"),
            ("Show.S01E02.Compilation.2026.1080p.WEB-DL.mkv", "Compilation"),
            ("Show.S01E02.Highlights.2026.1080p.WEB-DL.mkv", "Highlights"),
            ("Show.S01E02.Essence.2026.1080p.WEB-DL.mkv", "Essence"),
            ("Show.S01E02.Egg.2026.1080p.WEB-DL.mkv", "Egg"),
            ("Show.S01E02.Podcast.2026.1080p.WEB-DL.mkv", "Podcast"),
            ("Show.S01E02.Diary.2026.1080p.WEB-DL.mkv", "Diary"),
            ("Show.S01E02.Live.2026.1080p.WEB-DL.mkv", "Live"),
            # 结构化槽位识别（华语综艺专属衍生栏目）
            ("Up All Friday Night S01E18 Friend Night 2026 2160p WEB-DL H265-ADWeb", "FriendNight"),
            ("Divas Hit the Road S08E01 Airport 2026 2160p MGTV WEB-DL H265-ADWeb", "Airport"),
            ("Love Wins All S02E02 Islander 2026 1080p iQIYI WEB-DL H264-ADWeb", "Islander"),
            ("Infinity and Beyond S06E01 100 2026 2160p WEB-DL H265-ADWeb", "100"),
            ("Show S03E05 Party 2026 1080p WEB-DL H265-ADWeb", "Party"),
            # 已重命名中文路径槽位无损反解析
            ("花儿与少年 - S08E01 - Airport - 2160p.mkv", "Airport"),
            ("不想睡的星期五 - S01E01 - FriendNight - 2160p.mkv", "FriendNight"),
            ("声生不息 - S06E01 - 100 - 2160p.mkv", "100"),
            # SxxE00 兜底 Pilot（不抢占更具体变体，排除 E001）
            ("Singer S06E00 2026 2160p WEB-DL H265-ADWeb", "Pilot"),
            ("Singer S06E00 Plus 2026 2160p WEB-DL H265-ADWeb", "Plus"),
            ("Singer S06E001 2026 2160p WEB-DL H265-ADWeb", None),
            # 拆细后的中文高确定性词典
            (
                "[哈哈哈哈哈 第四季 村超特辑].Ha.Ha.Ha.Ha.Ha.Special.2024.S04E01.WEB-DL.4K.EDR.HEVC.AAC-CMCTV.mp4",
                "Special",
            ),
            ("综艺.S01E02.超前彩蛋.2026.2160p.WEB-DL.mkv", "Egg"),
            ("综艺.S01E02.超前营业.2026.2160p.WEB-DL.mkv", "Opening"),
            ("综艺.S01E02.抢先逛.2026.2160p.WEB-DL.mkv", "Peek"),
            ("综艺.S01E02.超前探班.2026.2160p.WEB-DL.mkv", "Backstage"),
            ("综艺.S01E02.超前企划.2026.2160p.WEB-DL.mkv", "Planning"),
            ("综艺.S01E02.会员精选.2026.2160p.WEB-DL.mkv", "Handpick"),
            ("综艺.S01E02.会员版.2026.2160p.WEB-DL.mkv", "VIP"),
            ("综艺.S01E02.会员Plus版.2026.2160p.WEB-DL.mkv", "Plus"),
            ("综艺.S01E02.一口气.2026.2160p.WEB-DL.mkv", "Binge"),
            ("综艺.S01E02.精编版.2026.2160p.WEB-DL.mkv", "Compilation"),
            ("综艺.S01E02.番外.2026.2160p.WEB-DL.mkv", "SideStory"),
            ("综艺.S01E02.沉浸版.2026.2160p.WEB-DL.mkv", "Immersive"),
            ("综艺.S01E02.全纪实.2026.2160p.WEB-DL.mkv", "Documentary"),
            ("综艺.S01E02.全纪录.2026.2160p.WEB-DL.mkv", "Record"),
            ("综艺.S01E02.长播客.2026.2160p.WEB-DL.mkv", "Podcast"),
            ("综艺.S01E01.先导片.2026.2160p.WEB-DL.mkv", "Pilot"),
        ]
        options = build_options()
        for title, expected in cases:
            with self.subTest(title=title):
                parsed = moviepilot_rust.parse_metainfo_fast(title, None, options)
                self.assertEqual(parsed["content_variant"], expected)

    def test_false_positive_guards(self):
        negatives = [
            "Special.Ops.Lioness.S01E01.2160p.PMTP.WEB-DL.DDP5.1.Atmos.H.265-NTb.mkv",
            "Pure.2019.S01E01.1080p.WEB-DL.H264-GROUP.mkv",
            "River.of.No.Return.S01E01.2026.2160p.IQ.WEB-DL.H.265.AAC.2.0-Pure@UBWEB.mkv",
            "Lanterns.S01E04.2160p.HBOMax.WEB-DL.DDP5.1.Atmos.HDR10Plus.H.265-CHDWEB.mkv",
            "Lanterns.S01E04.2160p.HBOMax.WEB-DL.DDP5.1.Atmos.HDR10.Plus.H.265-CHDWEB.mkv",
            "Andor.S02E01.2160p.Disney.Plus.WEB-DL.DDP5.1.H.265-FLUX.mkv",
            "Show.S01E01.2160p.Dolby.Plus.WEB-DL.H.265-FLUX.mkv",
            "我与超人的冒险 S03E03 1080p.WOW Presents Plus.WEB-DL.H264.AAC 2.0.mkv",
            "What a Wonderful World S01E07 2025 2160p WEB-DL DDP5.1 H265-Pure@HDSWEB [在人间 第07集 | 【去头尾广告纯享版】]",
            "The.Lincoln.Lawyer.S03E02.Special.Circumstances.2160p.NF.WEB-DL.H.265-CHDWEB.mkv",
            # 观众站红队压测检出的欧美误杀案例
            "Strictly Come Dancing S24E17 Blackpool Special 1080p iP WEB-DL AAC 2.0 H.264-SAiNT",
            "Frontline S2026E02 Crisis in Venezuela 2026 1080p AMZN WEB-DL DDP 2.0 H.264-RAWR",
            "Nova S53E03 Can Dogs Talk 2026 1080p AMZN WEB-DL DDP 2.0 H.264-RAWR",
            "Beyond the Gates S02E216 Monday November 23 2026 1080p AMZN WEB-DL DDP 2.0 H.264-ZdS",
            "Beyond the Gates S02E222 Thursday December 3 2026 1080p AMZN WEB-DL DDP 2.0 H.264-ZdS",
            "Andor - S01E01 - Kassa - 2160p.mkv",
            "暗黑 - S01E01 - Secrets.mkv",
            "绝命毒师 - S05E14 - Ozymandias.mkv",
            "绝命毒师 - S03E10 - Fly - 1080p.mkv",
            "权力的游戏 - S02E09 - Blackwater - 2160p.mkv",
            "我家那闺女 - S05E01 - 2160p.mkv",
            "我家那闺女 - S05E01 - ADWeb.mkv",
            "综艺.S01E02.沉浸式体验.2026.2160p.WEB-DL-ADWeb.mkv",
            "Show S01E01 Complete 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 REPACK 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 Part 1 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 Pt 2 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 V2 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 60fps 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 10bit 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 E01-E25 2026 2160p WEB-DL H265-ADWeb",
        ]
        options = build_options()
        for title in negatives:
            with self.subTest(title=title):
                parsed = moviepilot_rust.parse_metainfo_fast(title, None, options)
                self.assertIsNone(parsed["content_variant"])

    def test_custom_content_variant_rules_reverse_label_and_path_merge(self):
        options = dict(build_options())
        options["content_variant_rules"] = ["[invalid(", "(a+)+$ => Bad", "万事屋=>House"]
        parsed = moviepilot_rust.parse_metainfo_fast(
            "开始推理吧.万事屋.The.Truth.S03E03.2025.2160p.WEB-DL-ADWeb.mkv",
            None,
            options,
        )
        self.assertEqual(parsed["content_variant"], "House")

        renamed = moviepilot_rust.parse_metainfo_path_fast(
            "/media/开始推理吧/Season 3/开始推理吧 - S03E03 - House - 2160p.mkv",
            options,
        )
        self.assertEqual(renamed["content_variant"], "House")

        renamed_slot = moviepilot_rust.parse_metainfo_path_fast(
            "/media/花儿与少年/Season 8/花儿与少年 - S08E01 - Airport - 2160p.mkv",
            build_options(),
        )
        self.assertEqual(renamed_slot["content_variant"], "Airport")

        path_parsed = moviepilot_rust.parse_metainfo_path_fast(
            "/media/奔跑吧 (2014)/Season 14/奔跑吧 S14E01 2160p.WEB-DL.x265.DDP 2.0.Pure-ADWeb.mkv",
            build_options(),
        )
        self.assertEqual(path_parsed["content_variant"], "Pure")

    def test_four_digit_year_season_recognition(self):
        options = build_options()

        s2024 = moviepilot_rust.parse_metainfo_fast(
            "H!6 S2024 2024 2160p WEB-DL H265 AAC-ADWeb", None, options
        )
        self.assertEqual(s2024["begin_season"], 2024)
        self.assertEqual(s2024["year"], "2024")
        self.assertEqual(s2024["type"], "电视剧")

        s2025 = moviepilot_rust.parse_metainfo_fast(
            "H!6 S2025 2025 2160p WEB-DL H265 AAC-ADWeb", None, options
        )
        self.assertEqual(s2025["begin_season"], 2025)
        self.assertEqual(s2025["year"], "2025")

        s2026_ep = moviepilot_rust.parse_metainfo_fast(
            "Hello Saturday S2026E47 2026 2160p WEB-DL H265 AAC-ADWeb", None, options
        )
        self.assertEqual(s2026_ep["begin_season"], 2026)
        self.assertEqual(s2026_ep["begin_episode"], 47)
        self.assertEqual(s2026_ep["year"], "2026")

        non_year = moviepilot_rust.parse_metainfo_fast(
            "Sample Show S1080 2025 1080p WEB-DL H265-GROUP", None, options
        )
        self.assertIsNone(non_year["begin_season"])

    def test_custom_words_prefilter_with_subtitle_replacement(self):
        options = build_options(
            custom_words=[
                r"(?i)(Gundam)[.\s_]+00(?=[.\s_]+S\d{1,2}E\d{1,3}) => \1 OO",
                "仅副标题屏蔽词",
            ]
        )
        parsed = moviepilot_rust.parse_metainfo_fast(
            "GUNDAM.00.S02E01.1080p.WEB-DL-GROUP.mkv",
            "某剧 第01集 仅副标题屏蔽词",
            options,
        )
        self.assertEqual(parsed["begin_season"], 2)
        self.assertEqual(parsed["begin_episode"], 1)
        self.assertEqual(len(parsed["apply_words"]), 2)

    def test_phase3_redteam_recognition_fixes(self):
        options = dict(build_options())
        options["streaming_platforms"] = {
            "DISC": "Discovery Channel",
            "AMZN": "Amazon",
            "NF": "Netflix",
        }

        disc = moviepilot_rust.parse_metainfo_fast(
            "Beat Bobby Flay S45E02 1080p DISC WEB-DL AAC 2.0 H.264-RAWR", None, options
        )
        self.assertIsNone(disc["part"])
        self.assertEqual(disc["web_source"], "Discovery Channel")

        chosen = moviepilot_rust.parse_metainfo_fast(
            "The Chosen S06E06E07 00am - 8 30am 2160p AMZN WEB-DL DDP 5.1 H.265-FLUX",
            "拣选 第一季",
            options,
        )
        self.assertEqual(chosen["begin_season"], 6)
        self.assertEqual(chosen["begin_episode"], 6)
        self.assertEqual(chosen["end_episode"], 7)
        self.assertEqual(chosen["web_source"], "Amazon")
        self.assertEqual(chosen["audio_encode"], "DDP 5.1")

        sw = moviepilot_rust.parse_metainfo_fast(
            "Star Wars: Episode VI - Return of the Jedi 1983 1080p BluRay x264-GROUP",
            "星球大战第六集：武士复仇",
            options,
        )
        self.assertNotEqual(sw["type"], "电视剧")
        self.assertEqual(sw["en_name"], "Star Wars: Episode Vi Return Of The Jedi")

        good_partner = moviepilot_rust.parse_metainfo_fast(
            "Good Partner Season 2 S01E05 2026 1080p WEB-DL H264 AAC-ADWeb", None, options
        )
        self.assertEqual(good_partner["begin_season"], 2)
        self.assertEqual(good_partner["begin_episode"], 5)
        self.assertEqual(good_partner["en_name"], "Good Partner")

        doc_14th = moviepilot_rust.parse_metainfo_fast(
            "14TH 2026 1080p NF WEB-DL DDP 5.1 H.264-FLUX", None, options
        )
        self.assertEqual(doc_14th["en_name"], "14th")

        ddpa = moviepilot_rust.parse_metainfo_fast(
            "Nocturne S01E01 2026 2160p WEB-DL DDPA 5.1 H.265-FLUX", None, options
        )
        self.assertEqual(ddpa["audio_encode"], "DDPA 5.1")

        dvhdr = moviepilot_rust.parse_metainfo_fast(
            "Movie 2025 2160p WEB-DL DVHDR10+ H265-GROUP", None, options
        )
        self.assertEqual(dvhdr["resource_effect"], "HDR10+ DV")

    def test_dual_hardening_collector_western_packs_and_idempotence(self):
        options = dict(build_options())
        options["streaming_platforms"] = {
            **options.get("streaming_platforms", {}),
            "MGTV": "MGTV",
            "WETV": "WeTV",
        }

        # 1. collector 末尾 [Variant] 各种合法后继 + 英文标题 + 中文自由槽位 + 非 ASCII
        for title, expected in [
            ("大侦探 - S10E01 - [2160p] [FriendNight].WeTV.WEB-DL.H265-ADWeb.mkv", "FriendNight"),
            ("大侦探 - S10E01 - [2160p] [Airport]-ADWeb.mkv", "Airport"),
            ("大侦探 - S10E01 - [2160p] [Airport]-BiVerse@ADWeb.mkv", "Airport"),
            ("大侦探 - S10E01 - [2160p] [100].10bit.10bit-ADWeb.mkv", "100"),
            ("大侦探 - S10E01 - [2160p] [Airport].Apple TV+.WEB-DL.H265-ADWeb.mkv", "Airport"),
            ("大侦探 - S10E01 - [2160p] [Airport].Discovery Channel.WEB-DL.H265-ADWeb.mkv", "Airport"),
            ("Keep Running - S14E01 - 2160p [Airport].mkv", "Airport"),
            ("Keep Running - S14E01 - 2160p [FriendNight].mkv", "FriendNight"),
            ("Keep Running - S14E01 - 2160p [100].mkv", "100"),
            ("现在就出发 - S04E01 - 1080p [Camp].mkv", "Camp"),
            ("现在就出发 - S04E01 - 2160p [未播].mkv", "未播"),
            ("Show.E00.2025.1080p.WEB-DL.H264-ADWeb.mkv", "Pilot"),
        ]:
            with self.subTest(pos_title=title):
                parsed = moviepilot_rust.parse_metainfo_fast(title, None, options)
                self.assertEqual(parsed["content_variant"], expected)

        # 2. 防误杀（黑名单/字幕组/技术词/欧美剧/复合短语/父目录整季包）
        for title in [
            "暗黑 - S01E01 - 2160p [Secrets].mkv",
            "鬼灭之刃 - S01E01 - 1080p [LoliHouse].mkv",
            "鬼灭之刃 - S01E01 - 1080p [ANi].mkv",
            "鬼灭之刃 - S01E01 - 1080p [SweetSub].mkv",
            "剧名 - S01E01 - 2160p [10bit].mkv",
            "剧名 - S01E01 - 2160p [HDR].mkv",
            "剧名 - S01E01 - [2160p].mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x264-GROUP.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-WiKi.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-FRDS.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-CMCT.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-BeiTai.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-Audies.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-ADE.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-CHDWEB.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.AMZN.WEB-DL.DDP5.1.H.264-CHDWEB.mkv",
            "The.Boys.S01E01.Live.1080p.AMZN.WEB-DL.DDP5.1.H.264-FLUX.mkv",
            "The.Boys.S01E01.Live.1080p.BluRay.x265-WiKi.mkv",
            "Lost.S01E01.Special.1080p.BluRay.x264-GROUP.mkv",
            "Lost.S01E01.Special.1080p.BluRay.x264-WiKi.mkv",
            "Lost.S01E01.Special.1080p.DSNP.WEB-DL.H.264-HHWEB.mkv",
            "Show.S01E05.Plus.One.1080p.WEB-DL.H264-GROUP.mkv",
            "Show.S01E05.Pure.Evil.1080p.AMZN.WEB-DL.H264-NTb.mkv",
            "Show.S01E05.Extra.Credit.1080p.NF.WEB-DL.H264-FLUX.mkv",
            "奔跑吧.S14.全集+加更版.2160p",
            "合集+花絮",
        ]:
            with self.subTest(neg_title=title):
                parsed = moviepilot_rust.parse_metainfo_fast(title, None, options)
                self.assertIsNone(parsed["content_variant"])

        # 3. 识别/幂等/字幕反解析/蓝光原盘/上下集/Ma10p
        bdmv = moviepilot_rust.parse_metainfo_path_fast("/bdmv/BREAKING_BAD_S01D02", options)
        self.assertEqual(bdmv["begin_season"], 1)
        self.assertEqual(bdmv["part"], "Disc2")

        sub = moviepilot_rust.parse_metainfo_path_fast(
            "/tv/大侦探 (2016) {tmdb-71546}/Season 10/大侦探 - S10E01 - [2160p] [Airport].default.chi.zh-cn.ass",
            options,
        )
        self.assertEqual(sub["content_variant"], "Airport")

        variety_100 = moviepilot_rust.parse_metainfo_fast(
            "声生不息 - S06E01 - [2160p] [100].MGTV.WEB-DL.H265.DDP.2.0-ADWeb.mkv", None, options
        )
        self.assertEqual(variety_100["kind"], "video")
        self.assertEqual(variety_100["web_source"], "MGTV")
        self.assertEqual(variety_100["audio_encode"], "DDP 2.0")
        self.assertEqual(variety_100["content_variant"], "100")

        part_rg = moviepilot_rust.parse_metainfo_fast(
            "泰坦尼克号 (1997) {tmdb-597} - [2160p].UHD.BluRay.x265.10bit-WiKi-Part1.mkv", None, options
        )
        self.assertEqual(part_rg["resource_team"], "WiKi")
        self.assertEqual(part_rg["part"], "Part1")

        ma10p = moviepilot_rust.parse_metainfo_fast(
            "[VCB-Studio] Jujutsu Kaisen [01][Ma10p_1080p][x265_flac].mkv", None, options
        )
        self.assertEqual(ma10p["video_bit"], "10bit")

    def test_audit_six_deterministic_fixes(self):
        options = build_options()

        # 1. DDP5.1H.264 粘连编码拆分
        glued = moviepilot_rust.parse_metainfo_fast(
            "Glued.Codec.S01E01.2024.1080p.WEB-DL.DDP5.1H.264-ADWeb.mkv", None, options
        )
        self.assertEqual(glued["audio_encode"], "DDP 5.1")
        self.assertEqual(glued["video_encode"], "H264")

        # 2. x.265 / x.264 大小写统一
        dot_x265 = moviepilot_rust.parse_metainfo_fast(
            "Dot.Codec.2024.1080p.BluRay.x.265.10bit.AAC-FRDS.mkv", None, options
        )
        self.assertEqual(dot_x265["video_encode"], "x265 10bit")
        self.assertEqual(dot_x265["video_bit"], "10bit")

        dot_x264 = moviepilot_rust.parse_metainfo_fast(
            "Dot.Codec.2024.1080p.BluRay.x.264.AC3-CMCT.mkv", None, options
        )
        self.assertEqual(dot_x264["video_encode"], "x264")

        # 3. EPSiLON 官组
        epsilon = moviepilot_rust.parse_metainfo_fast(
            "The.Dark.Knight.2008.2160p.UHD.BluRay.REMUX.HEVC.HDR.DTS-HD.MA.5.1-EPSiLON.mkv",
            None,
            options,
        )
        self.assertEqual(epsilon["resource_team"], "EPSiLON")

        # 4. Blu-ray.UHD.DIY 词序
        bd_diy = moviepilot_rust.parse_metainfo_fast(
            "Top.Gun.Maverick.2022.2160p.Blu-ray.UHD.DIY.HEVC.TrueHD.7.1.Atmos-Group.mkv",
            None,
            options,
        )
        self.assertEqual(bd_diy["resource_type"], "UHD BluRay DIY")

        # 5. VP9 / MP3 / ALAC / EAC3 幂等回读
        vp9_eac3 = moviepilot_rust.parse_metainfo_fast(
            "Movie.2024.1080p.WEB-DL.VP9.10bit.EAC3.5.1-GRP.mkv", None, options
        )
        self.assertEqual(vp9_eac3["video_encode"], "VP9 10bit")
        self.assertEqual(vp9_eac3["audio_encode"], "EAC3 5.1")

        mp3 = moviepilot_rust.parse_metainfo_fast(
            "Movie.2024.1080p.WEB-DL.H264.MP3.2.0-GRP.mkv", None, options
        )
        self.assertEqual(mp3["audio_encode"], "MP3 2.0")

        alac = moviepilot_rust.parse_metainfo_fast(
            "Movie.2024.1080p.WEB-DL.H264.ALAC.2.0-GRP.mkv", None, options
        )
        self.assertEqual(alac["audio_encode"], "ALAC 2.0")

        # 6. 范围混装包护栏（含父目录路径继承不污染单集正片）
        for pack_title in [
            "再见爱人4 全12期 含加更版/先导片 1080P WEB-DL",
            "某综艺 第一季 1-12期 + 纯享",
            "某综艺 第一季 第1-12期 附先导片",
            "某综艺 S01E01-E12 含加更 1080p",
            "某综艺 先导片+1-12期 1080p",
        ]:
            with self.subTest(pack_title=pack_title):
                parsed = moviepilot_rust.parse_metainfo_fast(pack_title, None, options)
                self.assertIsNone(parsed["content_variant"])

        path_parsed = moviepilot_rust.parse_metainfo_path_fast(
            "/downloads/某综艺 S01E01-E12 含加更/某综艺 第01期 1080P.mp4",
            options,
        )
        self.assertIsNone(path_parsed["content_variant"])

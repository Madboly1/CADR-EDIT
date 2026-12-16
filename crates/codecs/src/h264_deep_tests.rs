//! H.264 above 8 bits and 4:2:2 through the decoder the app uses: the committed clips are decoded
//! with [`H264Decoder`] and the first picture is compared with a stored hash of its planes, so a
//! change that hands the app 8-bit or 4:2:0 samples where the stream is 10-bit 4:2:2 fails here.
//!
//! The clips are libx264 encodes of a 64x64 testsrc2 pattern, three frames, every frame an IDR:
//! `h264-422-10bit.h264` is High 4:2:2 Intra at 10 bits (`yuv422p10le`), `h264-420-8bit.h264` is
//! High at 8 bits (`yuv420p`). The 8-bit hash pins the unchanged 8-bit path.

use crate::video::{DecodedFrame, H264Decoder, VideoDecoder};
use filmcraft_frame::{Chroma, PixelData};

/// `h264-422-10bit.h264`: High 4:2:2 Intra, 10 bits (`yuv422p10le`), 64x64, three IDR frames.
const CLIP_422_10BIT_B64: &str = concat!(
    "AAAAAWd6EAq2y4hNgIgAAAMACAAAAwGQIAAAAAFo7gIyyLAAAAEGBf//TNxF6b3m2Ui3lizYINkj7u94MjY0IC0gY29yZSAx",
    "NjUgLSBILjI2NC9NUEVHLTQgQVZDIGNvZGVjIC0gQ29weWxlZnQgMjAwMy0yMDI1IC0gaHR0cDovL3d3dy52aWRlb2xhbi5v",
    "cmcveDI2NC5odG1sIC0gb3B0aW9uczogY2FiYWM9MSByZWY9MSBkZWJsb2NrPTE6MDowIGFuYWx5c2U9MHgzOjB4MTEzIG1l",
    "PWhleCBzdWJtZT03IHBzeT0xIHBzeV9yZD0xLjAwOjAuMDAgbWl4ZWRfcmVmPTAgbWVfcmFuZ2U9MTYgY2hyb21hX21lPTEg",
    "dHJlbGxpcz0xIDh4OGRjdD0xIGNxbT0wIGRlYWR6b25lPTIxLDExIGZhc3RfcHNraXA9MSBjaHJvbWFfcXBfb2Zmc2V0PS0y",
    "IHRocmVhZHM9MiBsb29rYWhlYWRfdGhyZWFkcz0xIHNsaWNlZF90aHJlYWRzPTAgbnI9MCBkZWNpbWF0ZT0xIGludGVybGFj",
    "ZWQ9MCBibHVyYXlfY29tcGF0PTAgY29uc3RyYWluZWRfaW50cmE9MCBiZnJhbWVzPTAgd2VpZ2h0cD0wIGtleWludD0xIGtl",
    "eWludF9taW49MSBzY2VuZWN1dD00MCBpbnRyYV9yZWZyZXNoPTAgcmM9Y3JmIG1idHJlZT0wIGNyZj0xOC4wIHFjb21wPTAu",
    "NjAgcXBtaW49MCBxcG1heD04MSBxcHN0ZXA9NCBpcF9yYXRpbz0xLjQwIGFxPTE6MS4wMACAAAABZYiEN2NTc708C+cktnGz",
    "eUzNTU+0/HnUgCCOFeO80Feb1m+ZKotgAXTM7CWpSaOJZWQU2zLcmxT73KsJBYofrYTetkEcn0WGzqXbug2veK2R1hbUcl5k",
    "lt9VgsQij1B7bimt3/AHT7gmCgM1Gwq47t7WsZenc6/kOdHcw2Vdr1DHGiaA0T8D6hOQZw/FLR4WnlKMbWY/2c0fQVs/LGun",
    "UE3l0Dymb9Xz+kOmDcb5McKv4SJNolWqlroeOE7fdh9C2YI9cUpTBX47yLfhATK6ID/+pt3qcll3UY0oEL1boUzAtx5zRqWr",
    "/FRNJzKlnKLxlzS7nEEtRV+q6ZBNVn5itWJ5pZJTqCFPppeW4/JiiQHz2TMmGLWCxaIrz+ktpC9B7NgD3wtdWx5672lR2iEL",
    "X0YrONYUsDQTg2R4fFawwDDBrnRduSlMH4p9xL1JNwErSndbEw7FefKJ7UGcHdQShlGkmNBrXJbXeBBIntkAhG7B99t43v7b",
    "5VfNKbmQhK8rbLt1sF7RP5X36wnYBY597o3cOk4RLWUg3XlGv+EoA9MTP5wizY9yCpi5tRiRlg2rUm/7phiprTslHtvkRTP5",
    "wX4aVgLPc5Hqrq4JihAy5W5DqAL7RXomfw7RjKNIDpLz4jlly5XjgYlKn7lCzB2T/VtVGQwJnFEqFPlxdv08nu3ueR+nQYfT",
    "/CBDB/J5KSlJgIfXjvQloSAMb9SgqDltKC0RnwPLPPceieRdL66w3qsKWP6wHVhdgGgILzAfVRMZYbC+O3D6uXe5M2Km07ZZ",
    "E+roVqYXgwQDq5tJB49/nV1Z3+GQNXfYHyyJOkjr7TXCqPDi+MbPRJe3dWwakj4OD/crXlCOOfGOzggDDz23w1v1sEe6wrTy",
    "CoKrXQSPqf1v21+9mSXgbZMrOv6ic56ZWVEGcjgRz3wjoc58h8UFZH1VgFyor8syiuA9I8cSpb4huyj61ENyZphXsyiKwle5",
    "2x0Qo0xbSbIrZVVKa4oZ46RlfCbOs7JFuf1F/H//C/XE0Slc9aRvTjl9CN4Y6I1OIO8gWdNJymuwACU/LpX9rKujqH3vgB0A",
    "kw7W7n1qPrRz751O6VLAZTBBvevdXEaQCXDsC6cbzFbQb9gM8s2FPLt3oWSnAMJJHsqsdHvL9+BEOU4wz/m9d8B77Pjq4hiv",
    "R+QEC6BxowRFuXjOxCI2aSjJSC+G+qmhrpcJ61Fz03mwoCi4pDZMs5N2tFetxvBxyrapPO7AKlFJuC6r/DY7NPi2/QiBguz6",
    "voT9UbbUtyEHIoqmCvGxzHVw/1Z7yVONCbLVd//YvZlDEXyMnO27FA04GHVsZNIBXCcYJqQyAEel+5DTz23iN4hmuzyWPxli",
    "zyQKNNQNrDKMSWhkiCsdaXD37MCNa/DVIk3m5f8p7k4U6Xdh94+ZPBtp/CpOD1GTdP5VcEd4dc22cnP6h1+824xsZL95vbT1",
    "Bpu7yTBpKD2ATb4Ii3n+RaQEzneY8Cn/Y7WPMHDSGyX7Lo57L1+qDsO3b4AQmvsRRyJODRLi9j4DSKCUc4rcqFT5q+EA8i8M",
    "RnG3e0AXDi2vUF0Z03jZe+kYD7DiVXi4z72+YbdQBLeAduUlnNm39CHUP5LB1LqS4Ww2UfTtA7JUAK3LOLSwIaU96Ot4xyi2",
    "718q3vALHtkqif6j7bIvWVr/qtZYTcKmt6j6goObktRgHxT1SOO2+k07Uy03UYXtwkFeWQVDsd7YtiMUGA+dcgnZRih0Su0m",
    "M57uAlVFmfGTlLykBJlWHSu1EOY38VSuRQdwTuSnq3C03h7Qnz8a7yytlrAYdLrSBlXC5dueS0pStlP2Pv+KO53s1OehoQ4C",
    "PKc3QtyJicqDnJ+zytbulzYgQPU3dyqdw1hhlNkkkAwJFMgFrnGZTSw121hamvaXdmMh/WdR+XLUUfrB7od/YSb+kkYUNFfW",
    "IZEACiaE3/ETkb38o2W+8Ya39LGVer6nOtQBSl34secXoUBUJU97a2yDG0WoMwDHADHdNyQdPajrX8aZvjXi8LxA4sV7CxOQ",
    "kS7J0kF6ylnPaQ197q2r4OMJ+dunItEEFY+zgn87vDPcHwU/p9bvmQ5oHMs+/vS0A8+amapQ1wvFB9BfVtj5sZJtM/i/Kyl8",
    "sEaQj7Ecg1KqgM1FG3dX0djLmvRv0abe5s//vORrgq8lgEOO/h806d3tfrW2plLROBKKaiXbatfqbpoypucV9O6iB0SXUv5f",
    "oBfmvHEUZxNQxH7xWq94H+9p1nWY4ZihGT9RqBlZzHbDPVV8mppgnk3J0jv28UAdHZtEvxGYT7jk+AKUOMKyBklXuxDArrjg",
    "6X88bSzJQUWwNtYeCfVFPBwV8hdyjAOiuKoL84qQHtTcPBVpo+Ens3LC9DaFuz06wQFa9cDDkQU1kKTJkk0LLRCtKpK5cDhC",
    "4SX8krHYNrSVQNjlH4LXStKD82m0VdZrMdoVFxUP2E23eQYh1RcfpuyWg2V9l8kFZD48Laf1bVrJMqeymMD4bSL7iqaD4mfM",
    "Vv2CfzY17ZZjJOUCIlx1EOUxWAVpL+oyiFSnDXPtVuz2cgOpEwF3InOdjwGn6mLlg+ehKZyvsrQMOaKaUdSFsa8QTvaDVDWA",
    "aWa0JXZ4oVqXlNinJ4v0zye19IwYYPOGErN2Skd9+LcfOne/9jIZGRWiO/dMqeJzIcUBzWWAW+AoMtUQOO7upt2sA/Gau0S3",
    "n3I20ZBd5T7YbQCIPFd6qgz5h1zuWdEHh2NoNOf7yJ+UV+REEKhfWah7k6BP1A+3U1gwhsd/F9R9KEOAxihQSZgcIrhtXp86",
    "1vrehlyF/3crkpN7JcNMXUd0aRBGTWWMGFGBPrfueXuIE21qKfLBZwarOkh0ZFpqmXOI3CrPxY1k0LoXn6U9XteiQTedg4ko",
    "DMEAAAABZ3oQCrbLiE2AiAAAAwAIAAADAZAgAAAAAWjuAjLIsAAAAWWIggJf2uOYaRpMPIR9BxMtl4o2hEVbBXRDNylb8Z6C",
    "W1TW2YZz6Nk1wGoq+SPPYp+3yu1U+gVQnHW+dsRLdQg4X94hxmIaeL1ZH+FHS1/ckCVaFB3wiCKWYWEE5daZ+L46tgervci5",
    "JyHXzeR6/PnG1U5PPn6C5fJ5+8q18UdfqpTEiExj/QGX6NwnZCc1wHFCX4hDIfx3TLgDFGEcYSKF5mwL1Zzi1foW2+oSDm+c",
    "crSA6g+4GslxfW645MDzja2QpPhYHMqDyOuzHYaVkJLAyG/RrcaSzT6HuAhcGIB4XstMheBEsyMqGVqM4KAC1VYdAfkpihzb",
    "gbpcUX7umUuBZ/uJIfh+s6ZyhGELyanz/GEqBAv2vPi8bt73KTWwNIHZlDnlCvRGl1Y5JKz0sFAKk+rxJqDYZ6TRI0rLmSol",
    "NPdouuTozclj+b2UeoOGvcZkIRDZ6V8ckoKhjBxZvgzIJQndbyEAQpK0bejYR546qDgzLo0BKmAr686ETTC0qONW5PqooBGp",
    "AnTtHaoQ8/jZm98o+0GP5GRyV1RAXRKGLuszMaou4x1+HJzLmDVFjLZadVW96ET597UgbDBhJhx+sU8RtUHohtFy5FbVbwSu",
    "ZBzxXxqL6m6z3JGVZtwoJVFwSLZBqOy2dTup+sX6VaICOpcFUb2Z4VemTHQvNdzMKuDCSbGjZryOSiOasUulpmB21zjvXv/9",
    "VxucJF51MGUzCmawBLKZ7MHfp05Bx2xj6jxPFh/K6labppZndF/LEmuE7fuuyQZiR+2DdsLszN7YMa5SjfKk4/EYNWK05qz4",
    "bRqMRv8+CdR1hBooXsutRQSUGkiMoznMPB+QoZzIp8r85KbaUTnZ0Tx2u49wrE2W+CSyzJgavPjkNWE5i3rvLkr/FNyX7nHK",
    "ScAUGvTH1dUP411FL5L2KGqUc80bW/QWOsN8zab4B1B6UlYvXcKDLSyptWSPKmLY0ecYlmJZy9hzDN9qtZ+G54j1+Q/pTpWg",
    "z89O8uBesnkcIfp4+uTadf7Pw1aPWefHLyjB7r5Y8I//etSVnB3OHL0xsiIL/PPZx+Ok/L34w7HgcbEf/yoZVfM3TemTLpXU",
    "gRZFNy6oGyG3qPzNf2AvkYM8uNOqYgld3wMbI2CgbTbAOqrg8BV2eDiHM3HAQfcZFal5vAkTAIF01O3fi8TAGHSzp62s/Ooc",
    "2I6RRIIWDOfwdAMR8673CzN8/HABYujioBgdKY8CO8Q6ewABIJ4Lp1mHbgggUs5CrOn0jA0tqfRfXTFcpwvspp8W0CL7/RoB",
    "i0yg/Yt1bE9EbXVy5Ev+zRbMlL9wuUqHR/xBnIEF2Y1ycO+/kefv2axv6Mh2cxqVDU+UgrjoYrRV6UPED98Xq6YjAMWczrZH",
    "xbCSQcFgkSeH+fAcmPdRfFGpBibJDsqKNvU3UjdQ7Kq4gfi7wlT2xBjqJNeYz1I97N0ppHbT7/DzDqv9rY7UTzlPw3omWTyz",
    "ckI4laHn9aOKaE/Sv0xlACTKD4SkGa0BXLRHl4WWu/dVDiIVNQLZnGN0JL3xIOqZc3C3u1QkzeYVDwlH3x5oc2JpGaIZcMIW",
    "gv//90v1qWG21VtN3nRtQ+XZ6cRTxM0jzZxFOuxkZXjyTocGnOxjOwC9TOLLe4K8+hn1ob47tpJc3/0J2ipywjWS+5Bj38iX",
    "c9kDLJLfGb/sp7WyR0pgNp0pz/Qh7lZkql6iCiu8+ZR0wVPVGFsEaH5SFlOqoL55G34RYkh91P/RCIRRdDEmbw1e9/WqoPJR",
    "9TOTaQTl9qGLDoQubjT0GhE5qRtXe6ahfmSFox56S5q2Ft2k9bPmOGlcZ+Aq0fdcvj2FsI7iDAUshmPWoT4Zp9+BvkpYdY8T",
    "H6CdANP1g4QyNub7rDq9jYvfrunUv6eiwVlRgayCZb2v7ZSsvkB5kXldIHVEhGBUSlz3yKMzjfA8bcI2Ma46urMVJE/dXKFn",
    "wBzZmOvFi+Gb8Z2JpUidCXn4v+eO+uar5CLj4s9tLZeR8Wu2kgShyRkCIhh6CKg2zHL1GIvkiqFgm0zIrs7RVruu35PSSC1n",
    "B8oZfEAAAAABZ3oQCrbLiE2AiAAAAwAIAAADAZAgAAAAAWjuAjLIsAAAAWWIhAl/2uOX08QHO1K6iQx/iEUbQoURFFRl5lxV",
    "x0FbutEZ6wTiv3ynxo59wYEins3dxaf4bJ/6d5q7mxQyYgB9LGq05ytDKDZM+Smx0uJvt9CkQ0RU7iZoEgNS9ZYAGFzVW0V/",
    "77+qCZIZfrSpq/zjaqaCoJvkaJhT/wSgKD3s+4ank0zbq+nayplrFLEKZ7CGNpC4oQwGmsQUUBbr1HrzBCOe4JwGuYydgu4C",
    "5o5r0wJyOALRLJR46QagtRMR7rb7Ry21Y4kSwzlzths7Y/2Q5JicoqsPgVxc332FTUmXGOpbPxlO/DuPKlB23zTh1/UdBGgv",
    "QMH0NFmThxTSThhMthQwZ4PGJEFPlgK2dTvOPqnw3V9vvQeAsBGYXgA3xQs5dnTAjfSuxqKTxuScmFKdhnbM5dz+QUL98357",
    "hyam3bE1NQdzEKjPgcI7UKLxKfrdfJ2qhle3L5Q+kRcUEgt32ctLrGQ8Fg6aPNNKf922nl2gcasxNO0f7P1DBqjgS9/1Iicy",
    "hATOx/b3hO2u/30XQx5rgLzh2MfPdTogOGK2xJ2LhXkGNT4PQaj0mxL16bSOq79edrF49KVCvkbDFoNklv2fjAjKHk036JeG",
    "q0iIwf8QY7CfpYgzcy4ZiOn6Ce8ABXSg1tiMwKdwPn4QWmreY4kCGl8gQVqEoJwIF5SrsTq+XayF15HGr7vEWy2DK3XMDNqv",
    "jiQAZUNCccHHcgj9EHlQiDjSDfFe0f6tYjON6MuhzzTMUrTdNg/NBVeRmDjfXZ2eBBsAzqZjdsA2Ypi0JR2DqUcts7NhiBWD",
    "N4XRg5HAyG0+V6PmXjgshCBdIigkn8nCRmeRWD8ToXaN78T+JIuHhR0XRPHag2CBWKVj7AqjeQA2TNlxu57cTlrt1DB6fTnG",
    "pmUenUWV+IQW8yFtkT7lbvjgKYuE0swrN5/5RwkRCx692gaqFokb6sLurDN3EIWOtETdcjOgNmpTs0f9TqFqxva2njORlMCS",
    "5aLpmrjeHlweSFP7mU+GUC5HlL0KZ5hn9Is4YX/7txBv/KSFtoZlVIeqa8nc3+KDKYma9Moh4zUs6w0VyfbI9C0YwibgXKQG",
    "sjdx76dRxN8cvOEuvkL7+Hpifw0sCy4nujBs8iqrceu4wd/kaL3o1B8UG1MTXBjpvsN0SYVogHm3qI1SyshyWGlP+fn5wzWj",
    "XOuWo9/PpH+mlvYsdMhxAjm5MPEtrxyBYsTU+kY92mQotvQeXwP8CdFAHTcVAx34SzqdSp9tcUlu7Lt9TA/EECTCFoZ4QmHq",
    "76oyXxck4RkOGpx0W7HDMSk06ufDTr1Rv8TkaQYfg8mzFGd6kIEjgiWz8DTW78tiqlAdtiBkFM2V/tu3GgL+LQhQQq3cjqLp",
    "zpmNtbChZaaOn6a8EzAS0mWr6mK1GM5KuFYWio5mcu28wbkQYotXv7a1YAb2m0WgvqB2YsQt6oCGTbKelS5mrtBMytGUCcoD",
    "VZDwlf0ulSNKTMseqn01hza6VzWLbZ+Vv98qpG8Gyy7X8oV2pRc/bgLvs/xFTnZLJSSyziCCJZBWQvXPhUiT24jI5Q5HYXkw",
    "XGPc+upVYDWfQ9QsQgIP3zXMsRUCDqZxGBgaeOcNJAxAJmcQOAeXCZwUzXfJuvW+SiVUC/5Qoi8aVIL4fZ7raOyZDV9g6W10",
    "akDtira4+IzDFqMTq7h3mbApUVATsH391e/BDV+OKiexmIo0zRbpf52Jdjo5vteboWV5aDcXJPZDJsdIY1MRGgLabOwkWR/D",
    "a5a2NKXFykGp/qVeRmga/1813Y/Qv/yJN875k3ji8S4XHx3Xa8RTDOXK9ZtpFvVkzITKjS24hBnh0AX8J0FVEjwMaJDVY1bh",
    "X0pebbl5zwkuzrf32Pp7E7AvNTJv527ilqm/wSU4A29A3040lt/pvbqEcuVFubKavFp+M8cufWx2tRCrp9mhziOn3Bj6XpiC",
    "qrlysCvbGY6JiCUmFWSHANFOnl3ZZdotJUKkgf7FFLfOUSrG1ijlZWvLWAipcs53GThArIes1tL2Edi/UL04lOuwaS4N7mYa",
    "/IpZ4WGgkYBg8/3mQDnToJGYRQWYdUEw40k8sRe1RfyewCRcuoWmQXcHPda4+W5n/d9fDQ=="
);

/// `h264-420-8bit.h264`: High, 8 bits (`yuv420p`), 64x64, three IDR frames.
const CLIP_420_8BIT_B64: &str = concat!(
    "AAAAAWdkEAqsuITYCIAAAAMAgAAAGQIAAAABaO4CMsiwAAABBgX//0zcRem95tlIt5Ys2CDZI+7veDI2NCAtIGNvcmUgMTY1",
    "IC0gSC4yNjQvTVBFRy00IEFWQyBjb2RlYyAtIENvcHlsZWZ0IDIwMDMtMjAyNSAtIGh0dHA6Ly93d3cudmlkZW9sYW4ub3Jn",
    "L3gyNjQuaHRtbCAtIG9wdGlvbnM6IGNhYmFjPTEgcmVmPTEgZGVibG9jaz0xOjA6MCBhbmFseXNlPTB4MzoweDExMyBtZT1o",
    "ZXggc3VibWU9NyBwc3k9MSBwc3lfcmQ9MS4wMDowLjAwIG1peGVkX3JlZj0wIG1lX3JhbmdlPTE2IGNocm9tYV9tZT0xIHRy",
    "ZWxsaXM9MSA4eDhkY3Q9MSBjcW09MCBkZWFkem9uZT0yMSwxMSBmYXN0X3Bza2lwPTEgY2hyb21hX3FwX29mZnNldD0tMiB0",
    "aHJlYWRzPTIgbG9va2FoZWFkX3RocmVhZHM9MSBzbGljZWRfdGhyZWFkcz0wIG5yPTAgZGVjaW1hdGU9MSBpbnRlcmxhY2Vk",
    "PTAgYmx1cmF5X2NvbXBhdD0wIGNvbnN0cmFpbmVkX2ludHJhPTAgYmZyYW1lcz0wIHdlaWdodHA9MCBrZXlpbnQ9MSBrZXlp",
    "bnRfbWluPTEgc2NlbmVjdXQ9NDAgaW50cmFfcmVmcmVzaD0wIHJjPWNyZiBtYnRyZWU9MCBjcmY9MTguMCBxY29tcD0wLjYw",
    "IHFwbWluPTAgcXBtYXg9NjkgcXBzdGVwPTQgaXBfcmF0aW89MS40MCBhcT0xOjEuMDAAgAAAAWWIhCdwI3O9PAvnu+HcqnNK",
    "aRLvrGzhiC6TyYNxWjEBxtouhpcBAE+DDfvTcdutIgZasQAjQRpGuKzkIRtqP3xBbl8VEVxrZdgWdfoU2cY+2bAKOMVjt0ZW",
    "t+2pBf22Y2EKv+hLWSYK2jHWmNxZhwNmZTz0+o3i8z5PnXybvkwUJmJH339/9lnF3j7KMnjOcrh2DDjxQbe3pu4ZD/kbubfv",
    "DSZZi1isivYA8PIxJ9WUzsGaQT5YcG2evnZ/aOvcN9Oauwy3z7hC3EF+bQBLUI1cFWc1kc32JJVwstRUcZNLqdGtpDtUOTp7",
    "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"
);

/// First picture of the 10-bit 4:2:2 clip: its three planes, tight.
const HASH_422_10BIT: u64 = 0x1693_cb6d_606a_03c4;
/// First picture of the 8-bit 4:2:0 clip: its three planes, tight.
const HASH_420_8BIT: u64 = 0xe01b_d4eb_49e7_34bf;

/// FNV-1a over the plane bytes, little-endian, planes in order: stable across machines and
/// platforms, which is all a regression constant needs.
fn hash8(planes: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in planes {
        for &b in *p {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
    }
    h
}

fn hash16(planes: &[&[u16]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in planes {
        for &s in *p {
            for b in s.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x1000_0000_01b3);
            }
        }
    }
    h
}

/// Standard base64 (padding included), so the clips travel as text in this file and the test needs
/// no fixture directory and no build step.
fn base64(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// Every picture of an Annex B clip, decoded in one call and drained.
fn decode_all(clip_b64: &str) -> Vec<DecodedFrame> {
    let clip = base64(clip_b64);
    let mut dec = H264Decoder::annexb();
    let mut frames = dec.decode(&clip, 0).expect("the clip decodes");
    frames.extend(dec.flush());
    frames
}

#[test]
fn high_422_10bit_reaches_the_app_as_a_deep_422_frame() {
    let frames = decode_all(CLIP_422_10BIT_B64);
    assert!(!frames.is_empty(), "the clip produced no picture");
    let f = &frames[0];
    assert_eq!((f.frame.width, f.frame.height), (64, 64));
    let PixelData::Yuv16 { planes, chroma, bits, alpha } = &f.frame.data else {
        panic!("a 10-bit picture must arrive as Yuv16, not {:?}", std::mem::discriminant(&f.frame.data));
    };
    assert_eq!(*chroma, Chroma::C422, "4:2:2 chroma, not 4:2:0");
    assert_eq!(*bits, 10);
    assert!(alpha.is_none());
    assert_eq!(planes[0].len(), 64 * 64, "luma plane");
    assert_eq!(planes[1].len(), 32 * 64, "4:2:2 chroma is half width, full height");
    assert_eq!(planes[2].len(), 32 * 64);
    assert!(planes[0].iter().all(|&s| s < 1024), "luma samples are 10-bit");
    assert!(planes[1].iter().chain(planes[2].iter()).all(|&s| s < 1024), "chroma samples are 10-bit");
    let h = hash16(&[&planes[0], &planes[1], &planes[2]]);
    assert_eq!(h, HASH_422_10BIT, "first 10-bit 4:2:2 picture changed");
}

#[test]
fn eight_bit_420_stays_byte_identical() {
    let frames = decode_all(CLIP_420_8BIT_B64);
    assert!(!frames.is_empty(), "the clip produced no picture");
    let f = &frames[0];
    assert_eq!((f.frame.width, f.frame.height), (64, 64));
    let PixelData::Yuv8 { planes, chroma, alpha } = &f.frame.data else {
        panic!("an 8-bit picture must stay Yuv8, not {:?}", std::mem::discriminant(&f.frame.data));
    };
    assert_eq!(*chroma, Chroma::C420);
    assert!(alpha.is_none());
    assert_eq!(planes[0].len(), 64 * 64);
    assert_eq!(planes[1].len(), 32 * 32);
    let h = hash8(&[&planes[0], &planes[1], &planes[2]]);
    assert_eq!(h, HASH_420_8BIT, "the 8-bit path must not change");
}

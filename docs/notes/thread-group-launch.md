# What launching thread groups costs on the host

Measured 2026-12-27 on an RTX 4090 (one card, one driver; nothing here is known of other cards), with
programs dispatched alone, 36 timed dispatches of each.

## The floor

A dispatch of 57,600 groups takes about 29.6 µs even when its program does nothing: about 0.51 µs per
thousand groups. The number of threads (16, 32, 48, 96 or 128 a group), the group's shape, group memory and
whether the dispatch is in one or two dimensions change nothing.

One shape is faster: a group of exactly 64 threads without group memory and with a simple body, 6 to 8 µs
for the same 57,600 groups. Wave operations alone do not lose it. A program of 64 threads with atomics and
several buffers did lose it (what exactly does it was not looked for).

A light program of many small groups is therefore as slow as the launch of its groups, whatever its code.
Three programs that do the same thing (the translation of `ffdb43445541c981`, which puts each ray of the
global illumination in the list of its bin, and two written anew for it) took the same 30 to 31 µs.

## Several console groups in one host group

The remedy is fewer, larger groups. In the joined form of a program (`tempo_shader::emit::as_joined`) `k`
console groups are one host group: the group's number, the thread's place in it and the offset of its
group memory are made from the flat thread index, and the dispatch is divided by `k` in x.
`ffdb43445541c981` with `k` = 4, against a model of its output (equal in 7 cases):

| Rows of rays in use | As now, µs | 4 groups in one, µs |
|---|---|---|
| none | 29.6 | 9.1 |
| a quarter | 30.6 | 12.4 |
| all | 31.0 | 23.8 |

In the title (rain street, 3840x2160 with the title's upscaler, one run of each, the card's ms a frame):

| Program | `ultra` as was | 4 in one | `high+` as was | 4 in one | `medium` as was | 4 in one |
|---|---|---|---|---|---|---|
| `cb6adcc6da2613ff` | 0.632 | 0.625 | 0.260 | 0.225 | 0.065 | 0.054 |
| `ffdb43445541c981` | 0.115 | 0.069 | 0.114 | 0.051 | 0.032 | 0.015 |
| `66d8f8f6a74feddb` | 0.113 | 0.079 | 0.111 | 0.049 | 0.028 | 0.012 |
| `34fb51b8a0312e82` | 0.266 | 0.249 | 0.262 | 0.252 | 0.257 | 0.240 |

About 0.10 ms at `ultra`, 0.17 ms at `high+` and 0.06 ms at `medium` (the last from an experiment before
the form required waves of 32). Programs of the same kind that do more work a thread or use
much group memory gained nothing (`17e736204a05a105`, `39f0e9aeb156a61c`, `5cf00dc39042edaf`,
`d2f4f8e0e2610d8c`).

Four programs of 64 threads that cover the screen, without group memory and with nothing across lanes, were
tried the same way (a crowded avenue at night and driving, `high`, one run of each):

| Program | As was | 4 in one |
|---|---|---|
| `68029c67dca01425` | 0.041 and 0.039 | 0.032 and 0.032 |
| `04be1ad677ff1627` | 0.024 and 0.025 | 0.022 and 0.022 |
| `11bbed94ee7a3243` | 0.076 and 0.076 | 0.079 and 0.069 |
| `565cc0b38920b229` | 0.018 and 0.017 | 0.023 and 0.022 |

Only the first is joined: the others gained nothing that a run shows. Those of 64 threads with group memory
were not tried.

## The rule

The four programs of the first table and `68029c67dca01425` have a joined form with `k` = 4
(`tempo_shader::emit::joined`), a host pipeline of its own beside the usual one, which is left as it was. It
holds where:

- the program's group is one console wave of 32, and the host runs waves of 32, which the form requires:
  each host wave is then one console group, so nothing the program does across lanes reaches another, and
  no barrier can hang on a neighbour; or the group has no memory of its own and does nothing across lanes,
  so that no thread knows of another, whatever the host's waves are;
- the program is dispatched directly (an indirect count is the title's, and would need a division on the
  card);
- x divides by `k`; else, and while the form is being made, the usual pipeline runs.

It is on by default on NVIDIA's cards, where it was measured. On the others it is off until
`TEMPO_JOIN_GROUPS=1` asks for it: whether a launch costs them the same is not known, and AMD's cards, which
also run waves of 64, are then held to 32 for these programs. The benchmark with and without it tells.

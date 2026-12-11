// The entries of `sites::TABLE`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // IrradianceCache_ShadowTrace_WithFar (wave32, 64-bit node test). Per thread a shadow
    // ray from the probe's position towards the light (direction the negated constant
    // vector at +0x110 of the constant buffer, t max the constant at +0x44): a near query,
    // then, when it missed and the far distance is past the near one, a far query against
    // the second structure from the moved origin with what is left of t max. Each walk
    // keeps the committed triangle's node pointer in v7 (0 before the walk) and leaves at
    // the first commit; the code after it reads only whether v7 is 0.
    Entry {
        hash: 0xf607_780a_a8e5_02d0,
        stale: &[],
        sites: &[
            // Near: structure view at table +0x80 (s[20:23], loaded at 0x5c); the root pointer
            // loaded at 0x384 from header +48. The loop is entered at 0x438 (from 0x428);
            // 0x430, which puts EXEC back, is reached only by its back edge from 0xb34; the
            // walk leaves to 0xb38. Instance mask: the instance's bit 30 of +48 (0x7d0), mask
            // bit 6. The cull multiplier folded at 0x940 is 0: no culling. The triangle path
            // commits without an opaque test (force opaque) and a commit ends the lane's walk
            // (0x9f8, 0xb28: accept the first hit). A triangle is taken at 0 <= t < t max
            // (0x9d8, 0x9f0): t min 0.
            Site {
                entry: 0x438,
                exit: 0xb38,
                test: 0x688,
                bottom: None,
                ray: [14, 16, 47, 17, 19, 21, 5],
                view: 0x5c,
                roots: &[0x384],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH,
                mask: 0x40,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(7, Meaning::Hit)],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
            // Far: structure view at table +0x60 (s[0:3], loaded at 0xb58); the root pointer
            // loaded at 0xbc4. Entered at 0xc30 (from 0xc24); 0xc28 only by the back edge
            // from 0x133c; leaves to 0x1340. Mask bit 6 (0xfc8). The cull multiplier at
            // 0x1148 is -1: with the instance's flags (no cull disable, clockwise front) a
            // positive denominator, a front face, is rejected: cull front faces. Force opaque,
            // first hit and t min 0 as the near walk.
            Site {
                entry: 0xc30,
                exit: 0x1340,
                test: 0xe80,
                bottom: None,
                ray: [46, 14, 15, 9, 17, 18, 13],
                view: 0xb58,
                roots: &[0xbc4],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_FRONT_FACING_TRIANGLES,
                mask: 0x40,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(7, Meaning::Hit)],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_RaytraceShadows_Mixed (wave32, 64-bit node test). Per thread a shadow ray from the
    // pixel's position, moved along its normal by a distance h the pixel's record holds,
    // towards the light (direction the negated constant vector at +0x110 of the constant
    // buffer at table +0, the same in every lane; t max a root constant; t min a hundredth
    // of h, in v7, which no walk writes). By a uniform root constant either the first
    // structure's query, then the second structure's for the lanes it missed that the
    // shadow test before it does not settle; or the second structure's query alone. Each
    // walk keeps the committed triangle's node pointer (0 before the walk), leaves at the
    // first commit, and the code after it reads the pointer only to form 0 for none, 1 for
    // a triangle and 2 for another node type (its bit 2) and to test that against 0. The
    // node tests' descriptors are constants made in the walk; the nodes' addresses are the
    // view's base address shifted plus the node pointer.
    Entry {
        hash: 0x0873_f80d_d84a_3c5c,
        stale: &[],
        sites: &[
            // First structure: view at table +0x80 (s[0:3], loaded at 0x62c); the root
            // pointer loaded at 0x6b0 from header +48. Entered at 0x6e0 (from 0x6d4); 0x6d8,
            // which puts EXEC back, only by the back edge from 0xddc; leaves to 0xde0, which
            // puts back the EXEC saved before the walk. Ray as the node test at 0x930 names
            // it, copied from the prologue's before E. Instance mask: bit 31 of the
            // instance's +48 (0xa78), mask bit 7. The cull multiplier at 0xbe8 is 0: no
            // culling. No opaque test on the triangle path (force opaque); a commit ends the
            // lane's walk (0xca0: accept the first hit). A triangle is taken at
            // v7 <= t (0xc80) and t < t max. The committed pointer is v15.
            Site {
                entry: 0x6e0,
                exit: 0xde0,
                test: 0x930,
                bottom: None,
                ray: [18, 21, 23, 26, 19, 22, 24],
                view: 0x62c,
                roots: &[0x6b0],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH,
                mask: 0x80,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 7, test: 0xc80 },
                outputs: &[(15, Meaning::Hit)],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
            // Second structure, alone: view at table +0x20 (s[4:7], loaded at 0x5dc); the
            // root pointer loaded at 0xec0. Entered at 0xf30 (from 0xf24); 0xf28 only by the
            // back edge from 0x162c; leaves to 0x1630, which puts EXEC back. Node test at
            // 0x1180. Mask: bit 30 (0x12c8), mask bit 6. The cull multiplier at 0x1438 is 1:
            // a negative denominator, a back face, is rejected: cull back faces. Force opaque,
            // first hit as the first walk; t min v7 (0x14d0). The committed pointer is v14.
            Site {
                entry: 0xf30,
                exit: 0x1630,
                test: 0x1180,
                bottom: None,
                ray: [8, 18, 20, 12, 44, 19, 25],
                view: 0x5dc,
                roots: &[0xec0],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0x40,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 7, test: 0x14d0 },
                outputs: &[(14, Meaning::Hit)],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
            // Second structure after the first: the same view load as the site before; the
            // root pointer loaded at 0xe30. Entered at 0x1660 (from 0xe8c); 0x1658 only by
            // the back edge from 0x1d6c; leaves to 0x1d70, which puts EXEC back. Node test at
            // 0x18b0. Mask bit 30 (0x19f8); cull multiplier 1 (0x1b78): cull back faces; t min
            // v7 (0x1c10). The committed pointer is v14. This walk writes registers the first
            // one writes, among them v15; the lanes that hit at the first site skip this one
            // and read the first site's v15 after it.
            Site {
                entry: 0x1660,
                exit: 0x1d70,
                test: 0x18b0,
                bottom: None,
                ray: [8, 21, 22, 23, 24, 25, 44],
                view: 0x5dc,
                roots: &[0xe30],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0x40,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 7, test: 0x1c10 },
                outputs: &[(14, Meaning::Hit)],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // LaserLightShadowRaytracing (wave32, 32-bit node tests: the top level walked by the
    // whole wave together, the bottom level per lane). Per thread a ray from a light's
    // origin along its normalised direction with t max from the light's record; the output
    // is t + 0.04 where a triangle was committed, else the largest float. Closest hit: a
    // commit keeps the triangle's node pointer and shortens t max to its t, and the walk
    // goes on.
    Entry {
        hash: 0x32ed_072b_9f84_5048,
        stale: &[],
        sites: &[
            // Structure view at table +0x20 (s[12:15], loaded at 0x74); the root pointer
            // loaded at 0xc4 from header +48 into a scalar (a root not above 0 skips the walk
            // as a miss, 0xec). Entered at 0x170, the loop head, by falling in from the
            // direction's setup (0x16c) and by back edges from inside the walk; leaves to
            // 0xcc8. The walk keeps EXEC as at E (each narrowing is put back before the walk
            // goes on or leaves). Top-level node test at 0x1c8 (descriptor base from the
            // view), bottom-level node test at 0x880. Instance mask: +48 against 0xd5000000
            // (0x3bc): 0xd5. The cull multiplier at 0x7f0 is 1: cull back faces. No opaque
            // test on the triangle path: force opaque. A triangle is taken at 0 <= t < t max
            // (0xaec, 0xaf8): t min 0; it sets v7 to its node pointer (0 before the walk) and
            // v4 to t. v14 counts iterations from 0 (0x180, 0x894); the code after X takes
            // a count past 0xfffe as a hit.
            Site {
                entry: 0x170,
                exit: 0xcc8,
                test: 0x1c8,
                bottom: Some(0x880),
                ray: [4, 1, 2, 3, 6, 9, 11],
                view: 0x74,
                roots: &[0xc4],
                flags: FORCE_OPAQUE | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(7, Meaning::Hit), (14, Meaning::Zero), (4, Meaning::CommittedTOrEntry)],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_GatherAlphaVBuffer_WithFar (wave32, 64-bit node tests). Per thread a ray from a cell
    // of the view's grid along one of 16 directions, t max a constant (10000 when negative).
    // Lanes outside a sphere trace the first structure alone (site 1); the others trace the
    // second (site 2) and, where that commits nothing, the first again from where the ray
    // leaves the sphere with what is left of t max (site 3); then every lane traces the
    // second structure straight up (site 4). Four copies of one walk, each a closest-hit
    // search with a candidate body: for each candidate the body reads a record of a title
    // buffer at the instance's contribution plus the geometry index and decides by its flag
    // bits and the face whether to commit; it keeps the nearest t of some rejected classes
    // (some with the instance's ID or a record word) in registers of its own, which the code
    // after X reads. A commit sets the committed registers from the candidate's and shortens
    // t max; the walk goes on. The node tests' descriptors are constants made in the walk;
    // nodes are addressed from the view's base address shifted plus the node pointer. After
    // sites 1 to 3 the code reads the committed instance's contribution, its index, the
    // triangle's geometry and primitive (by the pointer's kind) through the committed
    // pointers, each a load whose address is the view's base plus the pointer's offset.
    Entry {
        hash: 0x36f0_4a4e_d0ad_1d9b,
        stale: &[],
        sites: &[
            // First structure, alone: view at table +0x20 (s[12:15], loaded at 0x260); the
            // root pointer loaded at 0x470. Entered at 0x518 (from 0x508); 0x510, which puts
            // EXEC back, only by the back edge from 0xeec; leaves to 0xef0, which puts back
            // the EXEC saved before the walk. Node test at 0x780. Instance mask: +48 against
            // 0x48000000 (0x8c4). The cull multiplier at 0xa38 is 0: no culling. The walk's
            // opacity bits are the constant 2 (0xa3c), so every triangle goes to the body:
            // force non-opaque. A triangle is taken at 0 <= t < t max (0xac4, 0xadc). The
            // body runs from 0xb4c to the select at 0xd7c, which commits where v53 is all
            // ones. Committed: triangle pointer v18 and instance pointer v15 (0 before the
            // walk), t max v11, hit kind v16, the barycentrics v6 and v5 (0 before the walk);
            // v39 is all ones when the iteration cap was reached. The candidate: t v37, hit
            // kind v48, triangle pointer v19, instance pointer v21. The body reads the
            // candidate instance's +52 and +60 and its triangle's +48, and for one class
            // the instance's +48; after X the code reads the committed instance's +52, +60
            // (three times) and +112 and the triangle's +48 (twice) and +52 or +56.
            Site {
                entry: 0x518,
                exit: 0xef0,
                test: 0x780,
                bottom: None,
                ray: [11, 25, 27, 30, 24, 26, 28],
                view: 0x260,
                roots: &[0x470],
                flags: FORCE_NON_OPAQUE,
                mask: 0x48,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (18, Meaning::Hit),
                    (15, Meaning::Instance),
                    (11, Meaning::CommittedTOrEntry),
                    (16, Meaning::HitKind),
                    (6, Meaning::BaryI),
                    (5, Meaning::BaryJ),
                    (39, Meaning::Zero),
                ],
                loads: &[
                    (0xf84, Field::Contribution),
                    (0xfb0, Field::Base),
                    (0xfe0, Field::Geometry),
                    (0x1028, Field::Base),
                    (0x1058, Field::Geometry),
                    (0x109c, Field::InstanceIndex),
                    (0x10cc, Field::Base),
                    (0x1114, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0xb4c,
                    j: 0xd7c,
                    decision: 53,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[(37, Meaning::T), (48, Meaning::HitKind), (19, Meaning::Hit), (21, Meaning::Instance)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0xb84, Field::Contribution),
                        (0xbb0, Field::Base),
                        (0xbe0, Field::Geometry),
                        (0xce4, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Second structure: view at table +0x60 (s[28:31], loaded at 0x248); the root
            // pointer loaded at 0x1360. Entered at 0x1418 (from 0x1408); 0x1410 only by the
            // back edge from 0x1ee4; leaves to 0x1ee8, which puts EXEC back. Node test at
            // 0x1670. Mask 0x48 (0x17b4); no culling (0x1928); force non-opaque (0x192c). The
            // body runs from 0x1a3c to the select at 0x1d74 (v62 all ones commits).
            // Committed: triangle pointer v22, instance pointer v23, t max v28, hit kind v20,
            // barycentrics v6 and v5, iteration count v25. The candidate: t v45, hit kind v55,
            // triangle pointer v10, instance pointer v29. The body reads the candidate
            // instance's +52, +60 (twice) and +48 (twice), its triangle's +48 and +52 or +56.
            // With the next site a pair: its loads after X are those after both.
            Site {
                entry: 0x1418,
                exit: 0x1ee8,
                test: 0x1670,
                bottom: None,
                ray: [28, 33, 35, 37, 31, 34, 36],
                view: 0x248,
                roots: &[0x1360],
                flags: FORCE_NON_OPAQUE,
                mask: 0x48,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (22, Meaning::Hit),
                    (23, Meaning::Instance),
                    (28, Meaning::CommittedTOrEntry),
                    (20, Meaning::HitKind),
                    (6, Meaning::BaryI),
                    (5, Meaning::BaryJ),
                    (25, Meaning::Zero),
                ],
                loads: &[
                    (0x2aa0, Field::Contribution),
                    (0x2acc, Field::Base),
                    (0x2afc, Field::Geometry),
                    (0x2b44, Field::Base),
                    (0x2b74, Field::Geometry),
                    (0x2bc4, Field::InstanceIndex),
                    (0x2bf0, Field::Base),
                    (0x2c38, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x1a3c,
                    j: 0x1d74,
                    decision: 62,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[(45, Meaning::T), (55, Meaning::HitKind), (10, Meaning::Hit), (29, Meaning::Instance)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x1a74, Field::Contribution),
                        (0x1aa0, Field::Base),
                        (0x1ad0, Field::Geometry),
                        (0x1bd4, Field::InstanceId),
                        (0x1c54, Field::Base),
                        (0x1ca0, Field::Primitive),
                        (0x1d0c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(2),
            },
            // First structure again, on the lanes the second site committed nothing, from
            // where the ray leaves the sphere: the view load of site 1; the root pointer loaded
            // at 0x1fb0. Entered at 0x2020 (from 0x2014); 0x2018 only by the back edge from
            // 0x29dc; leaves to 0x29e0, which puts EXEC back. Node test at 0x2278. Mask 0x48
            // (0x23bc); no culling (0x2530); force non-opaque (0x2534). The body runs from
            // 0x2644 to the select at 0x286c (v57 all ones commits); it starts from the
            // registers the previous site's body kept. Committed as the previous site, t max
            // v27. The candidate: t v45, hit kind v55, triangle pointer v31, instance pointer
            // v32. The body reads the candidate instance's +52, +60 and +48 and its
            // triangle's +48.
            Site {
                entry: 0x2020,
                exit: 0x29e0,
                test: 0x2278,
                bottom: None,
                ray: [27, 37, 38, 39, 40, 41, 42],
                view: 0x260,
                roots: &[0x1fb0],
                flags: FORCE_NON_OPAQUE,
                mask: 0x48,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (22, Meaning::Hit),
                    (23, Meaning::Instance),
                    (27, Meaning::CommittedTOrEntry),
                    (20, Meaning::HitKind),
                    (6, Meaning::BaryI),
                    (5, Meaning::BaryJ),
                    (25, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x2644,
                    j: 0x286c,
                    decision: 57,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[(45, Meaning::T), (55, Meaning::HitKind), (31, Meaning::Hit), (32, Meaning::Instance)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x267c, Field::Contribution),
                        (0x26a8, Field::Base),
                        (0x26d8, Field::Geometry),
                        (0x281c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(1),
            },
            // Second structure, straight up from the cell: the view load of site 2; the root
            // pointer loaded at 0x39cc. Entered at 0x3a58 (from 0x3a48); 0x3a50 only by the
            // back edge from 0x4344; leaves to 0x4348, which puts EXEC back. Node test at
            // 0x3cb8. Mask: +48 against 0x58000000 (0x3e04). The cull multiplier at 0x3f58 is
            // 1: cull back faces. The opacity bits are the instance's flags (0x3f50) and the
            // triangle's opaque bit decides with them (0x402c, 0x4038), as D3D12 does: no
            // opacity flag. The body runs from 0x4040 to the select at 0x41f4 (v48 all ones
            // commits). Committed: triangle pointer v23, t max v4. The candidate: t v37,
            // triangle pointer v7, instance pointer v12. The body reads the candidate
            // instance's +52, +60 and +48 and its triangle's +48; nothing after X reads
            // structure memory.
            Site {
                entry: 0x3a58,
                exit: 0x4348,
                test: 0x3cb8,
                bottom: None,
                ray: [4, 26, 27, 29, 13, 8, 28],
                view: 0x248,
                roots: &[0x39cc],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(23, Meaning::Hit), (4, Meaning::CommittedTOrEntry)],
                loads: &[],
                body: Some(Body {
                    c: 0x4040,
                    j: 0x41f4,
                    decision: 48,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[(37, Meaning::T), (7, Meaning::Hit), (12, Meaning::Instance)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x4074, Field::Contribution),
                        (0x40a0, Field::Base),
                        (0x40d0, Field::Geometry),
                        (0x416c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_Primary_GatherVBuffer_WithFar (wave32, 64-bit node tests). A wave is one probe, a lane one
    // ray from the probe's position along one of the probe's directions. Eight copies of one walk
    // against three structure views (table +0x80, the near structure; +0x40, the far one; +0xc0),
    // each a closest-hit search whose opacity bits are the constant 2 (force non-opaque) with no
    // culling and t min 0. A first phase traces, by a uniform word of the probe and whether the
    // origin lies outside a sphere: the near structure alone (site 1), the far one alone (site 2), or
    // the near one (site 5) and then, where it committed nothing, the far one from where the ray
    // leaves the sphere with what is left of t max (site 8). A second phase, on the lanes the first
    // left with no hit and no back face, traces again from a moved origin: the far structure alone
    // (site 3), or the near one (site 4) and then the far one (site 6) as before. Last, some lanes
    // trace the third view (site 7). Sites 1 to 6 and 8 run a candidate body: it reads a record of a
    // title buffer at the candidate instance's contribution plus its geometry index and decides by
    // its flag bits and the face whether to commit; it keeps the nearest t of some rejected classes
    // (some with the instance's ID, or a word of the record index and primitive index) in registers
    // of its own, which the code after X reads. A commit sets the committed registers from the
    // candidate's and shortens t max; the walk goes on. After sites 1 to 6 and 8 the code reads
    // the committed instance's contribution and index and the triangle's geometry and primitive
    // (by the pointer's kind) through the committed pointers.
    Entry {
        hash: 0x3592_426e_3e91_42d8,
        stale: &[],
        sites: &[
            // Near structure, alone: view at table +0x80 (s[56:59], loaded at 0x34c); the root pointer
            // loaded at 0x8d8 from header +48. Entered at 0xe60 (from 0x97c); 0xe58, which puts EXEC back,
            // only by the back edge from 0x193c; leaves to 0x1940, which puts back the EXEC saved before
            // the walk. Node test at 0x10c8. Instance mask: +48 against 0x58000000 (0x120c). The cull
            // multiplier at 0x1380 is 0: no culling. The opacity bits are the constant 2 (0x1384), so
            // every triangle goes to the body: force non-opaque. A triangle is taken at 0 <= t < t max
            // (0x1414, 0x1424). The body runs from 0x1494 to the select at 0x17cc, which commits where
            // v60 is all ones. Committed: triangle pointer v22 and instance pointer v21 (0 before the
            // walk), t max v20, hit kind v12, the barycentrics v13 and v14; v44 is all ones when the
            // iteration cap was reached. The candidate: t v42, hit kind v53, triangle pointer v10,
            // instance pointer v27. The body reads the candidate instance's +52, +60 (twice) and +48
            // (twice), its triangle's +48 and +52 or +56; after X the code reads the committed
            // instance's +52, +60 (three times) and +112 and the triangle's +48 (twice) and +52 or +56.
            Site {
                entry: 0xe60,
                exit: 0x1940,
                test: 0x10c8,
                bottom: None,
                ray: [20, 30, 32, 35, 29, 31, 33],
                view: 0x34c,
                roots: &[0x8d8],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (22, Meaning::Hit),
                    (21, Meaning::Instance),
                    (20, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (44, Meaning::Zero),
                ],
                loads: &[
                    (0x19ec, Field::Contribution),
                    (0x1a18, Field::Base),
                    (0x1a48, Field::Geometry),
                    (0x1a90, Field::Base),
                    (0x1ac0, Field::Geometry),
                    (0x1b08, Field::InstanceIndex),
                    (0x1b3c, Field::Base),
                    (0x1b80, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x1494,
                    j: 0x17cc,
                    decision: 60,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (42, Meaning::T),
                        (53, Meaning::HitKind),
                        (10, Meaning::Hit),
                        (27, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x14cc, Field::Contribution),
                        (0x14f8, Field::Base),
                        (0x1528, Field::Geometry),
                        (0x162c, Field::InstanceId),
                        (0x16ac, Field::Base),
                        (0x16f8, Field::Primitive),
                        (0x1764, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Far structure, alone: view at table +0x40 (s[24:27], loaded at 0x344); the root pointer
            // loaded at 0xb38. Entered at 0x1c18 (from 0xbd0); 0x1c10 only by the back edge from 0x25ec;
            // leaves to 0x25f0, which puts EXEC back. Node test at 0x1e80. Mask 0x58 (0x1fc4); no culling
            // (0x2138); force non-opaque (0x213c). The body runs from 0x224c to the select at 0x247c (v54
            // all ones commits). Committed: triangle pointer v11, instance pointer v16, t max v20, hit
            // kind v12, barycentrics v13 and v14, cap flag v40. The candidate: t v38, hit kind v49,
            // triangle pointer v19, instance pointer v22. The body reads the candidate instance's +52,
            // +60 and +48 and its triangle's +48; after X the loads are site 1's.
            Site {
                entry: 0x1c18,
                exit: 0x25f0,
                test: 0x1e80,
                bottom: None,
                ray: [20, 26, 28, 31, 25, 27, 29],
                view: 0x344,
                roots: &[0xb38],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (11, Meaning::Hit),
                    (16, Meaning::Instance),
                    (20, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (40, Meaning::Zero),
                ],
                loads: &[
                    (0x2684, Field::Contribution),
                    (0x26b0, Field::Base),
                    (0x26e0, Field::Geometry),
                    (0x2728, Field::Base),
                    (0x2758, Field::Geometry),
                    (0x27a0, Field::InstanceIndex),
                    (0x27d0, Field::Base),
                    (0x2814, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x224c,
                    j: 0x247c,
                    decision: 54,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (38, Meaning::T),
                        (49, Meaning::HitKind),
                        (19, Meaning::Hit),
                        (22, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x2284, Field::Contribution),
                        (0x22b0, Field::Base),
                        (0x22e0, Field::Geometry),
                        (0x23e4, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Second phase, far structure alone: the view load of site 2; the root pointer loaded at
            // 0x2ab4. Entered at 0x2b48 (from 0x2b3c); 0x2b40 only by the back edge from 0x351c; leaves
            // to 0x3520, which puts EXEC back. Node test at 0x2db0. Mask 0x58 (0x2ef4); no culling
            // (0x3068); force non-opaque (0x306c). The body runs from 0x317c to the select at 0x33ac (v60
            // all ones commits). Committed: triangle pointer v20, instance pointer v21, t max v17, hit
            // kind v12, barycentrics v13 and v14 (entering with the values the first phase left, 0 on
            // its misses), cap flag v46. The candidate: t v44, hit kind v55, triangle pointer v23,
            // instance pointer v26. The body's loads are site 2's; after X the loads are site 1's.
            Site {
                entry: 0x2b48,
                exit: 0x3520,
                test: 0x2db0,
                bottom: None,
                ray: [17, 32, 34, 41, 31, 33, 35],
                view: 0x344,
                roots: &[0x2ab4],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (20, Meaning::Hit),
                    (21, Meaning::Instance),
                    (17, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (46, Meaning::Zero),
                ],
                loads: &[
                    (0x35b4, Field::Contribution),
                    (0x35e0, Field::Base),
                    (0x3610, Field::Geometry),
                    (0x3658, Field::Base),
                    (0x3688, Field::Geometry),
                    (0x36cc, Field::InstanceIndex),
                    (0x36f8, Field::Base),
                    (0x3744, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x317c,
                    j: 0x33ac,
                    decision: 60,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (44, Meaning::T),
                        (55, Meaning::HitKind),
                        (23, Meaning::Hit),
                        (26, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x31b4, Field::Contribution),
                        (0x31e0, Field::Base),
                        (0x3210, Field::Geometry),
                        (0x3314, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Second phase, near structure: the view load of site 1; the root pointer loaded at 0x39a8.
            // Entered at 0x3a50 (from 0x3a44); 0x3a48 only by the back edge from 0x451c; leaves to
            // 0x4520, which puts EXEC back. Node test at 0x3ca8. Mask 0x58 (0x3dec); no culling (0x3f60);
            // force non-opaque (0x3f64). The body runs from 0x4074 to the select at 0x43ac (v70 all ones
            // commits). Committed: triangle pointer v20, instance pointer v30, t max v36, hit kind v12,
            // barycentrics v13 and v14, iteration count v32 (0 before the walk). The candidate: t v53,
            // hit kind v63, triangle pointer v22, instance pointer v34. The body's loads are site 1's.
            // With site 6 a pair: its loads after X are those after both.
            Site {
                entry: 0x3a50,
                exit: 0x4520,
                test: 0x3ca8,
                bottom: None,
                ray: [36, 40, 43, 46, 39, 41, 45],
                view: 0x34c,
                roots: &[0x39a8],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (20, Meaning::Hit),
                    (30, Meaning::Instance),
                    (36, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (32, Meaning::Zero),
                ],
                loads: &[
                    (0x5cd8, Field::Contribution),
                    (0x5d04, Field::Base),
                    (0x5d34, Field::Geometry),
                    (0x5d7c, Field::Base),
                    (0x5dac, Field::Geometry),
                    (0x5df8, Field::InstanceIndex),
                    (0x5e2c, Field::Base),
                    (0x5e70, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x4074,
                    j: 0x43ac,
                    decision: 70,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (53, Meaning::T),
                        (63, Meaning::HitKind),
                        (22, Meaning::Hit),
                        (34, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x40ac, Field::Contribution),
                        (0x40d8, Field::Base),
                        (0x4108, Field::Geometry),
                        (0x420c, Field::InstanceId),
                        (0x4290, Field::Base),
                        (0x42d8, Field::Primitive),
                        (0x4344, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(5),
            },
            // First phase, near structure, before site 8: the view load of site 1; the root pointer
            // loaded at 0xd48. Entered at 0x4650 (from 0xdf0); 0x4648 only by the back edge from 0x511c
            // (and from a block nothing reaches); leaves to 0x5120, which puts EXEC back. Node test at
            // 0x48a8. Mask 0x58 (0x49ec); no culling (0x4b60); force non-opaque (0x4b64). The body runs
            // from 0x4c74 to the select at 0x4fac (v63 all ones commits). Committed: triangle pointer
            // v20, instance pointer v25, t max v28, hit kind v12, barycentrics v13 and v14, iteration
            // count v27. The candidate: t v46, hit kind v56, triangle pointer v10, instance pointer v30.
            // The body's loads are site 1's. With site 8 a pair: its loads after X are those after both.
            Site {
                entry: 0x4650,
                exit: 0x5120,
                test: 0x48a8,
                bottom: None,
                ray: [28, 33, 36, 39, 32, 35, 37],
                view: 0x34c,
                roots: &[0xd48],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (20, Meaning::Hit),
                    (25, Meaning::Instance),
                    (28, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (27, Meaning::Zero),
                ],
                loads: &[
                    (0x97a8, Field::Contribution),
                    (0x97d4, Field::Base),
                    (0x9804, Field::Geometry),
                    (0x984c, Field::Base),
                    (0x987c, Field::Geometry),
                    (0x98c8, Field::InstanceIndex),
                    (0x98f4, Field::Base),
                    (0x9940, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x4c74,
                    j: 0x4fac,
                    decision: 63,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (46, Meaning::T),
                        (56, Meaning::HitKind),
                        (10, Meaning::Hit),
                        (30, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x4cac, Field::Contribution),
                        (0x4cd8, Field::Base),
                        (0x4d08, Field::Geometry),
                        (0x4e0c, Field::InstanceId),
                        (0x4e90, Field::Base),
                        (0x4ed8, Field::Primitive),
                        (0x4f44, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(7),
            },
            // Second phase, far structure after site 4, on the lanes it committed nothing, from where
            // the ray leaves the sphere: the view load of site 2; the root pointer loaded at 0x45d4.
            // Entered at 0x5258 (from 0x4640); 0x5250 only by the back edge from 0x5c14; leaves to
            // 0x5c18, which puts EXEC back. Node test at 0x54b0. Mask 0x58 (0x55f4); no culling (0x5768);
            // force non-opaque (0x576c). The body runs from 0x587c to the select at 0x5aa4 (v61 all ones
            // commits); it starts from the registers site 4's body kept. Committed as site 4, t max v17.
            // The candidate: t v49, hit kind v59, triangle pointer v22, instance pointer v35. The body
            // reads the candidate instance's +52, +60 and +48 and its triangle's +48.
            Site {
                entry: 0x5258,
                exit: 0x5c18,
                test: 0x54b0,
                bottom: None,
                ray: [17, 36, 38, 39, 40, 41, 42],
                view: 0x344,
                roots: &[0x45d4],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (20, Meaning::Hit),
                    (30, Meaning::Instance),
                    (17, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (32, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x587c,
                    j: 0x5aa4,
                    decision: 61,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (49, Meaning::T),
                        (59, Meaning::HitKind),
                        (22, Meaning::Hit),
                        (35, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x58b4, Field::Contribution),
                        (0x58e0, Field::Base),
                        (0x5910, Field::Geometry),
                        (0x5a54, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(3),
            },
            // Last, the third view at table +0xc0 (s[0:3], loaded at 0x7724); the root pointer loaded at
            // 0x779c. Entered at 0x77e8 (from 0x77d8); 0x77e0 only by the back edge from 0x7f64; leaves
            // to 0x7f68, which puts EXEC back. Node test at 0x7a50. Instance mask: any bit of +48's top
            // byte (0x7b94): 0xff. No culling (0x7cf8); force non-opaque (0x7cfc). The non-opaque path
            // is code inside one block: it keeps the nearest front face's t in v17 and commits a back
            // face. The body runs from 0x7e04 to the select at 0x7e18, which takes the candidate's
            // triangle pointer where the hit kind v47 is not 0xfe. Before the body the walk has the
            // kind from the denominator's sign in v47 and the instance's counter-clockwise bit in v49,
            // which the body XORs together. Committed: triangle pointer v19, t max v14, cap flag v46.
            // The candidate: t v43, the kind v47, the bit v49 (0: the query's front face holds the
            // instance's winding), triangle pointer v18. Nothing reads structure memory outside the
            // walk but the root.
            Site {
                entry: 0x77e8,
                exit: 0x7f68,
                test: 0x7a50,
                bottom: None,
                ray: [14, 31, 33, 40, 30, 32, 35],
                view: 0x7724,
                roots: &[0x779c],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(19, Meaning::Hit), (14, Meaning::CommittedTOrEntry), (46, Meaning::Zero)],
                loads: &[],
                body: Some(Body {
                    c: 0x7e04,
                    j: 0x7e18,
                    decision: 47,
                    commit: Commit::Ne(0xfe),
                    candidates: &[
                        (43, Meaning::T),
                        (47, Meaning::HitKind),
                        (49, Meaning::Zero),
                        (18, Meaning::Hit),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[],
                }),
                uniform: &[],
                pair: None,
            },
            // First phase, far structure after site 5, on the lanes it committed nothing, from where the
            // ray leaves the sphere: the view load of site 2; the root pointer loaded at 0x51d8. Entered
            // at 0x8d28 (from 0x524c); 0x8d20 only by the back edge from 0x96e4 (and from a block nothing
            // reaches); leaves to 0x96e8, which puts EXEC back. Node test at 0x8f80. Mask 0x58 (0x90c4);
            // no culling (0x9238); force non-opaque (0x923c). The body runs from 0x934c to the select at
            // 0x9574 (v58 all ones commits); it starts from the registers site 5's body kept. Committed
            // as site 5, t max v29. The candidate: t v46, hit kind v56, triangle pointer v32, instance
            // pointer v33. The body reads the candidate instance's +52, +60 and +48 and its triangle's
            // +48.
            Site {
                entry: 0x8d28,
                exit: 0x96e8,
                test: 0x8f80,
                bottom: None,
                ray: [29, 34, 35, 36, 37, 38, 39],
                view: 0x344,
                roots: &[0x51d8],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (20, Meaning::Hit),
                    (25, Meaning::Instance),
                    (29, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (27, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x934c,
                    j: 0x9574,
                    decision: 58,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (46, Meaning::T),
                        (56, Meaning::HitKind),
                        (32, Meaning::Hit),
                        (33, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x9384, Field::Contribution),
                        (0x93b0, Field::Base),
                        (0x93e0, Field::Geometry),
                        (0x9524, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(4),
            },
        ],
    },
    // A probe gather (wave32, 64-bit node tests), built as 3592 is: a wave is one probe, a lane one
    // ray from the probe's position along one of its directions; the same eight walks against the
    // same three views (s5-table +0x80, +0x40, +0xc0), in the same two phases and the same pairs
    // (sites 5 and 8 in the first, 4 and 6 in the second), site 7 last. Each walk is a closest-hit
    // search with force non-opaque, no culling and t min 0. The candidate bodies (all but site 7)
    // read a material record at the candidate instance's contribution plus its geometry index and
    // decide by its flag bits and the face, keeping the nearest t of some rejected classes (some
    // with the instance's ID or a word of the record index and primitive index) for the code
    // after X; after sites 1 to 6 and 8 the code reads the committed instance's contribution and
    // index and the triangle's geometry and primitive through the committed pointers.
    Entry {
        hash: 0xb58e_b3ca_6ee4_6427,
        stale: &[],
        sites: &[
            // Near structure, alone: view at table +0x80 (s[56:59], loaded at 0x98); the root pointer
            // loaded at 0x7f0 from header +48. Entered at 0xd80 (from 0x898); 0xd78, which puts EXEC
            // back, only by the back edge from 0x1848 (and from a block nothing reaches); leaves to
            // 0x1860, which puts back the EXEC saved before the walk. Node test at 0xfe8. Instance mask:
            // +48 against 0x58000000 (0x112c). The cull multiplier at 0x12a0 is 0: no culling. The
            // opacity bits are the constant 2 (0x12a4): force non-opaque. A triangle is taken at
            // 0 <= t < t max (0x1334). The body runs from 0x13b4 to the select at 0x16ec, which commits
            // where v61 is all ones. Committed: triangle pointer v23 and instance pointer v22 (0 before
            // the walk), t max v21, hit kind v12, barycentrics v13 and v14; v45 is all ones when the
            // iteration cap was reached. The candidate: t v43, hit kind v54, triangle pointer v15,
            // instance pointer v28. The body reads the candidate instance's +52, +60 (twice) and +48
            // (twice), its triangle's +48 and +52 or +56; after X the code reads the committed
            // instance's +52, +60 (three times) and +112 and the triangle's +48 (twice) and +52 or +56.
            Site {
                entry: 0xd80,
                exit: 0x1860,
                test: 0xfe8,
                bottom: None,
                ray: [21, 31, 33, 36, 30, 32, 34],
                view: 0x98,
                roots: &[0x7f0],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (23, Meaning::Hit),
                    (22, Meaning::Instance),
                    (21, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (45, Meaning::Zero),
                ],
                loads: &[
                    (0x190c, Field::Contribution),
                    (0x1938, Field::Base),
                    (0x1968, Field::Geometry),
                    (0x19b0, Field::Base),
                    (0x19e0, Field::Geometry),
                    (0x1a28, Field::InstanceIndex),
                    (0x1a50, Field::Base),
                    (0x1aa0, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x13b4,
                    j: 0x16ec,
                    decision: 61,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (43, Meaning::T),
                        (54, Meaning::HitKind),
                        (15, Meaning::Hit),
                        (28, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x13ec, Field::Contribution),
                        (0x1418, Field::Base),
                        (0x1448, Field::Geometry),
                        (0x154c, Field::InstanceId),
                        (0x15cc, Field::Base),
                        (0x1618, Field::Primitive),
                        (0x1684, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Far structure, alone: view at table +0x40 (s[52:55], loaded at 0x7c); the root pointer
            // loaded at 0xa54. Entered at 0x1b38 (from 0xaec); 0x1b30 only by the back edge from 0x24f8;
            // leaves to 0x2510, which puts EXEC back. Node test at 0x1da0. Mask 0x58 (0x1ee4); no culling
            // (0x2058); force non-opaque (0x205c). The body runs from 0x216c to the select at 0x239c (v55
            // all ones commits). Committed: triangle pointer v15, instance pointer v17, t max v21, hit
            // kind v12, barycentrics v13 and v14, cap flag v41. The candidate: t v39, hit kind v50,
            // triangle pointer v20, instance pointer v24. The body reads the candidate instance's +52,
            // +60 and +48 and its triangle's +48; after X the loads are site 1's.
            Site {
                entry: 0x1b38,
                exit: 0x2510,
                test: 0x1da0,
                bottom: None,
                ray: [21, 27, 29, 32, 26, 28, 30],
                view: 0x7c,
                roots: &[0xa54],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (15, Meaning::Hit),
                    (17, Meaning::Instance),
                    (21, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (41, Meaning::Zero),
                ],
                loads: &[
                    (0x25a4, Field::Contribution),
                    (0x25d0, Field::Base),
                    (0x2600, Field::Geometry),
                    (0x2648, Field::Base),
                    (0x2678, Field::Geometry),
                    (0x26c0, Field::InstanceIndex),
                    (0x26f0, Field::Base),
                    (0x2734, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x216c,
                    j: 0x239c,
                    decision: 55,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (39, Meaning::T),
                        (50, Meaning::HitKind),
                        (20, Meaning::Hit),
                        (24, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x21a4, Field::Contribution),
                        (0x21d0, Field::Base),
                        (0x2200, Field::Geometry),
                        (0x2304, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Second phase, far structure alone: the view load of site 2; the root pointer loaded at
            // 0x29d4. Entered at 0x2a68 (from 0x2a5c); 0x2a60 only by the back edge from 0x3428; leaves
            // to 0x3440, which puts EXEC back. Node test at 0x2cd0. Mask 0x58 (0x2e14); no culling
            // (0x2f88); force non-opaque (0x2f8c). The body runs from 0x309c to the select at 0x32cc (v61
            // all ones commits). Committed: triangle pointer v21, instance pointer v22, t max v18, hit
            // kind v12, barycentrics v13 and v14, cap flag v47. The candidate: t v45, hit kind v56,
            // triangle pointer v24, instance pointer v27. The body's loads are site 2's; after X the
            // loads are site 1's.
            Site {
                entry: 0x2a68,
                exit: 0x3440,
                test: 0x2cd0,
                bottom: None,
                ray: [18, 33, 35, 42, 32, 34, 36],
                view: 0x7c,
                roots: &[0x29d4],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (22, Meaning::Instance),
                    (18, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (47, Meaning::Zero),
                ],
                loads: &[
                    (0x34d4, Field::Contribution),
                    (0x3500, Field::Base),
                    (0x3530, Field::Geometry),
                    (0x3578, Field::Base),
                    (0x35a8, Field::Geometry),
                    (0x35ec, Field::InstanceIndex),
                    (0x3618, Field::Base),
                    (0x3664, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x309c,
                    j: 0x32cc,
                    decision: 61,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (45, Meaning::T),
                        (56, Meaning::HitKind),
                        (24, Meaning::Hit),
                        (27, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x30d4, Field::Contribution),
                        (0x3100, Field::Base),
                        (0x3130, Field::Geometry),
                        (0x3234, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Second phase, near structure: the view load of site 1; the root pointer loaded at 0x38c8.
            // Entered at 0x3970 (from 0x3964); 0x3968 only by the back edge from 0x4428; leaves to
            // 0x4440, which puts EXEC back. Node test at 0x3bc8. Mask 0x58 (0x3d0c); no culling (0x3e80);
            // force non-opaque (0x3e84). The body runs from 0x3f94 to the select at 0x42cc (v72 all ones
            // commits). Committed: triangle pointer v21, instance pointer v31, t max v37, hit kind v12,
            // barycentrics v13 and v14, iteration count v33. The candidate: t v54, hit kind v64,
            // triangle pointer v23, instance pointer v38. The body's loads are site 1's. With site 6 a
            // pair: its loads after X are those after both.
            Site {
                entry: 0x3970,
                exit: 0x4440,
                test: 0x3bc8,
                bottom: None,
                ray: [37, 41, 43, 47, 40, 42, 45],
                view: 0x98,
                roots: &[0x38c8],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (31, Meaning::Instance),
                    (37, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (33, Meaning::Zero),
                ],
                loads: &[
                    (0x5bf8, Field::Contribution),
                    (0x5c24, Field::Base),
                    (0x5c54, Field::Geometry),
                    (0x5c9c, Field::Base),
                    (0x5ccc, Field::Geometry),
                    (0x5d18, Field::InstanceIndex),
                    (0x5d48, Field::Base),
                    (0x5d90, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x3f94,
                    j: 0x42cc,
                    decision: 72,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (54, Meaning::T),
                        (64, Meaning::HitKind),
                        (23, Meaning::Hit),
                        (38, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x3fcc, Field::Contribution),
                        (0x3ff8, Field::Base),
                        (0x4028, Field::Geometry),
                        (0x412c, Field::InstanceId),
                        (0x41ac, Field::Base),
                        (0x41f8, Field::Primitive),
                        (0x4264, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(5),
            },
            // First phase, near structure, before site 8: the view load of site 1; the root pointer
            // loaded at 0xc64. Entered at 0x4570 (from 0xd0c); 0x4568 only by the back edge from 0x5028
            // (and from a block nothing reaches); leaves to 0x5040, which puts EXEC back. Node test at
            // 0x47c8. Mask 0x58 (0x490c); no culling (0x4a80); force non-opaque (0x4a84). The body runs
            // from 0x4b94 to the select at 0x4ecc (v64 all ones commits). Committed: triangle pointer
            // v21, instance pointer v26, t max v29, hit kind v12, barycentrics v13 and v14, iteration
            // count v28. The candidate: t v47, hit kind v57, triangle pointer v11, instance pointer v17.
            // The body's loads are site 1's. With site 8 a pair: its loads after X are those after both.
            Site {
                entry: 0x4570,
                exit: 0x5040,
                test: 0x47c8,
                bottom: None,
                ray: [29, 34, 37, 40, 33, 35, 39],
                view: 0x98,
                roots: &[0xc64],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (26, Meaning::Instance),
                    (29, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (28, Meaning::Zero),
                ],
                loads: &[
                    (0x8f70, Field::Contribution),
                    (0x8f9c, Field::Base),
                    (0x8fcc, Field::Geometry),
                    (0x9014, Field::Base),
                    (0x9044, Field::Geometry),
                    (0x9090, Field::InstanceIndex),
                    (0x90c4, Field::Base),
                    (0x9108, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x4b94,
                    j: 0x4ecc,
                    decision: 64,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (47, Meaning::T),
                        (57, Meaning::HitKind),
                        (11, Meaning::Hit),
                        (17, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x4bcc, Field::Contribution),
                        (0x4bf8, Field::Base),
                        (0x4c28, Field::Geometry),
                        (0x4d2c, Field::InstanceId),
                        (0x4dac, Field::Base),
                        (0x4df8, Field::Primitive),
                        (0x4e64, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(7),
            },
            // Second phase, far structure after site 4, on the lanes it committed nothing, from where
            // the ray leaves the sphere: the view load of site 2; the root pointer loaded at 0x44f4.
            // Entered at 0x5178 (from 0x4560); 0x5170 only by the back edge from 0x5b20; leaves to
            // 0x5b38, which puts EXEC back. Node test at 0x53d0. Mask 0x58 (0x5514); no culling (0x5688);
            // force non-opaque (0x568c). The body runs from 0x579c to the select at 0x59c4 (v62 all ones
            // commits); it starts from the registers site 4's body kept. Committed as site 4, t max v18.
            // The candidate: t v50, hit kind v60, triangle pointer v23, instance pointer v36. The body
            // reads the candidate instance's +52, +60 and +48 and its triangle's +48.
            Site {
                entry: 0x5178,
                exit: 0x5b38,
                test: 0x53d0,
                bottom: None,
                ray: [18, 37, 39, 40, 41, 42, 43],
                view: 0x7c,
                roots: &[0x44f4],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (31, Meaning::Instance),
                    (18, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (33, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x579c,
                    j: 0x59c4,
                    decision: 62,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (50, Meaning::T),
                        (60, Meaning::HitKind),
                        (23, Meaning::Hit),
                        (36, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x57d4, Field::Contribution),
                        (0x5800, Field::Base),
                        (0x5830, Field::Geometry),
                        (0x5974, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(3),
            },
            // Last, the third view at table +0xc0 (s[0:3], loaded at 0x6f90); the root pointer loaded at
            // 0x7010. Entered at 0x7050 (from 0x7044); 0x7048 only by the back edge from 0x77b8; leaves
            // to 0x77d0, which puts EXEC back. Node test at 0x72b8. Instance mask: any bit of +48's top
            // byte (0x73fc): 0xff. No culling (0x7568); force non-opaque (0x756c). As 3592's site 7: the
            // body, from 0x766c to the select at 0x7680, keeps the nearest front face's t in v19 and
            // commits where the hit kind v49 is not 0xfe, a back face; it XORs the instance's
            // counter-clockwise bit v51 into the kind from the denominator's sign v49 itself.
            // Committed: triangle pointer v29, t max v18, cap flag v48. The candidate: t v45, the kind
            // v49, the bit v51 (0), triangle pointer v20.
            Site {
                entry: 0x7050,
                exit: 0x77d0,
                test: 0x72b8,
                bottom: None,
                ray: [18, 33, 35, 42, 32, 34, 37],
                view: 0x6f90,
                roots: &[0x7010],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(29, Meaning::Hit), (18, Meaning::CommittedTOrEntry), (48, Meaning::Zero)],
                loads: &[],
                body: Some(Body {
                    c: 0x766c,
                    j: 0x7680,
                    decision: 49,
                    commit: Commit::Ne(0xfe),
                    candidates: &[
                        (45, Meaning::T),
                        (49, Meaning::HitKind),
                        (51, Meaning::Zero),
                        (20, Meaning::Hit),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[],
                }),
                uniform: &[],
                pair: None,
            },
            // First phase, far structure after site 5, on the lanes it committed nothing, from where the
            // ray leaves the sphere: the view load of site 2; the root pointer loaded at 0x50f8. Entered
            // at 0x84f0 (from 0x516c); 0x84e8 only by the back edge from 0x8e98; leaves to 0x8eb0, which
            // puts EXEC back. Node test at 0x8748. Mask 0x58 (0x888c); no culling (0x8a00); force
            // non-opaque (0x8a04). The body runs from 0x8b14 to the select at 0x8d3c (v59 all ones
            // commits); it starts from the registers site 5's body kept. Committed as site 5, t max v30.
            // The candidate: t v47, hit kind v57, triangle pointer v33, instance pointer v34. The body
            // reads the candidate instance's +52, +60 and +48 and its triangle's +48.
            Site {
                entry: 0x84f0,
                exit: 0x8eb0,
                test: 0x8748,
                bottom: None,
                ray: [30, 35, 36, 37, 38, 39, 40],
                view: 0x7c,
                roots: &[0x50f8],
                flags: FORCE_NON_OPAQUE,
                mask: 0x58,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (26, Meaning::Instance),
                    (30, Meaning::CommittedTOrEntry),
                    (12, Meaning::HitKind),
                    (13, Meaning::BaryI),
                    (14, Meaning::BaryJ),
                    (28, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x8b14,
                    j: 0x8d3c,
                    decision: 59,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (47, Meaning::T),
                        (57, Meaning::HitKind),
                        (33, Meaning::Hit),
                        (34, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x8b4c, Field::Contribution),
                        (0x8b78, Field::Base),
                        (0x8ba8, Field::Geometry),
                        (0x8cec, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(4),
            },
        ],
    },
    // CS_ScreenProbes_TraceRays_RayBinning_BVH_Mixed_ShaderBinning_WithFar (wave32, 64-bit node
    // tests). A lane is one ray of a screen probe: its origin the probe's position, its direction
    // decoded from the ray's word, t max from a cascade search (10000 when negative). Lanes outside
    // a sphere trace the structure at s5-table +0x20 alone (site 1); the others trace the one at
    // +0x60 (site 2) and, where that commits nothing, the +0x20 one again from where the ray leaves
    // the sphere with what is left of t max (site 3). Sites 1 to 3 are closest-hit searches that
    // cull back faces, with the instance's flags and the triangle's opaque bit deciding opacity as
    // D3D12 does; a non-opaque candidate goes to a body that reads a record of a title buffer at the
    // candidate instance's contribution plus its geometry index and decides by its flag bits whether
    // to commit, keeping the nearest t of some rejected classes (some with the instance's ID or a
    // word of the record index and primitive index) in registers of its own for the code after X.
    // After sites 1 to 3 the code reads the committed instance's contribution and index and the
    // triangle's geometry and primitive (by the pointer's kind). Then, on the lanes with no hit, the
    // structure at +0xc0 is traced (site 4), and on the lanes site 2 hit, the same structure again
    // (site 5): both with every triangle non-opaque and no culling, a body inside one block that
    // keeps the nearest front face's t and commits a back face, as 3592's site 7.
    Entry {
        hash: 0xf22a_76fc_b967_ee59,
        stale: &[],
        sites: &[
            // Outside the sphere: view at table +0x20 (s[20:23], loaded at 0x600); the root pointer
            // loaded at 0x7e8 from header +48. Entered at 0x8b0 (from 0x8a0); 0x8a8, which puts EXEC
            // back, only by the back edge from 0x120c (and from a block nothing reaches); leaves to
            // 0x1210, which puts back the EXEC saved before the walk. Node test at 0xb1c. Instance
            // mask: +48 against 0xda000000 (0xc5c). The cull multiplier at 0xdd0 is 1: cull back
            // faces. The opacity bits are the instance's flags (0xdc8) and the triangle's opaque bit
            // decides with them (0xeb4, 0xedc), as D3D12 does: no opacity flag; an opaque triangle
            // commits without the body. A triangle is taken at 0 <= t < t max (0xe64, 0xe74). The
            // body runs from 0xee4 to the select at 0x109c, which commits where v59 is all ones.
            // Committed: triangle pointer v30 and instance pointer v31 (0 before the walk), t max
            // v28, hit kind v29, the barycentrics v17 and v27 (0 before the walk); v45 is all ones
            // when the iteration cap was reached. The candidate: t v44, triangle pointer v20,
            // instance pointer v22 (its hit kind, v55, only the select at J reads: the body
            // decides by the record alone). The body reads the candidate instance's +52, +60 and
            // +48 and its triangle's +48; after X the code reads the committed instance's +52, +60
            // (three times) and +112 and the triangle's +48 (twice) and +52 or +56.
            Site {
                entry: 0x8b0,
                exit: 0x1210,
                test: 0xb1c,
                bottom: None,
                ray: [28, 33, 35, 41, 26, 32, 36],
                view: 0x600,
                roots: &[0x7e8],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0xda,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (30, Meaning::Hit),
                    (31, Meaning::Instance),
                    (28, Meaning::CommittedTOrEntry),
                    (29, Meaning::HitKind),
                    (17, Meaning::BaryI),
                    (27, Meaning::BaryJ),
                    (45, Meaning::Zero),
                ],
                loads: &[
                    (0x12ac, Field::Contribution),
                    (0x12d8, Field::Base),
                    (0x1308, Field::Geometry),
                    (0x1354, Field::Base),
                    (0x1384, Field::Geometry),
                    (0x13d0, Field::InstanceIndex),
                    (0x1404, Field::Base),
                    (0x1444, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0xee4,
                    j: 0x109c,
                    decision: 59,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (44, Meaning::T),
                        (20, Meaning::Hit),
                        (22, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0xf1c, Field::Contribution),
                        (0xf48, Field::Base),
                        (0xf78, Field::Geometry),
                        (0x1014, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Inside the sphere: view at table +0x60 (s[24:27], loaded at 0x1620); the root pointer
            // loaded at 0x16c4. Entered at 0x1738 (from 0x172c); 0x1730 only by the back edge from
            // 0x21ac; leaves to 0x21b0, which puts EXEC back. Node test at 0x1994. Mask 0xda
            // (0x1ad4); cull back faces (0x1c50); opacity as site 1 (0x1c48, 0x1d34, 0x1d5c). The
            // body runs from 0x1d64 to the select at 0x203c (v68 all ones commits). Committed:
            // triangle pointer v35, instance pointer v36, t max v37, hit kind v30, barycentrics v33
            // and v34, iteration count v25. The candidate: t v52, triangle pointer v17, instance
            // pointer v26. The body reads the candidate instance's +52, +60 (twice) and +48
            // (twice), its triangle's +48 and +52 or +56. With the next site a pair: its loads after
            // X are those after both.
            Site {
                entry: 0x1738,
                exit: 0x21b0,
                test: 0x1994,
                bottom: None,
                ray: [37, 29, 42, 43, 44, 45, 46],
                view: 0x1620,
                roots: &[0x16c4],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0xda,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (35, Meaning::Hit),
                    (36, Meaning::Instance),
                    (37, Meaning::CommittedTOrEntry),
                    (30, Meaning::HitKind),
                    (33, Meaning::BaryI),
                    (34, Meaning::BaryJ),
                    (25, Meaning::Zero),
                ],
                loads: &[
                    (0x2d10, Field::Contribution),
                    (0x2d3c, Field::Base),
                    (0x2d70, Field::Geometry),
                    (0x2db8, Field::Base),
                    (0x2dec, Field::Geometry),
                    (0x2e38, Field::InstanceIndex),
                    (0x2e6c, Field::Base),
                    (0x2eac, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x1d64,
                    j: 0x203c,
                    decision: 68,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (52, Meaning::T),
                        (17, Meaning::Hit),
                        (26, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x1d9c, Field::Contribution),
                        (0x1dc8, Field::Base),
                        (0x1df8, Field::Geometry),
                        (0x1e94, Field::InstanceId),
                        (0x1f14, Field::Base),
                        (0x1f60, Field::Primitive),
                        (0x1fdc, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(2),
            },
            // The structure of site 1 again, on the lanes the previous site committed nothing, from
            // where the ray leaves the sphere: the view load of site 1; the root pointer loaded at
            // 0x2280. Entered at 0x22e8 (from 0x22dc); 0x22e0 only by the back edge from 0x2c3c;
            // leaves to 0x2c40, which puts EXEC back. Node test at 0x2544. Mask 0xda (0x2684); cull
            // back faces (0x2800); opacity as site 1 (0x27f8, 0x28e4, 0x290c). The body runs from
            // 0x2914 to the select at 0x2acc (v60 all ones commits); it starts from the registers
            // the previous site's body kept. Committed as the previous site (entering with its
            // hit kind and barycentrics), t max v26. The candidate: t v49, triangle pointer v27,
            // instance pointer v28. The body reads the candidate instance's +52, +60
            // and +48 and its triangle's +48.
            Site {
                entry: 0x22e8,
                exit: 0x2c40,
                test: 0x2544,
                bottom: None,
                ray: [26, 29, 37, 43, 44, 45, 46],
                view: 0x600,
                roots: &[0x2280],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0xda,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (35, Meaning::Hit),
                    (36, Meaning::Instance),
                    (26, Meaning::CommittedTOrEntry),
                    (30, Meaning::HitKind),
                    (33, Meaning::BaryI),
                    (34, Meaning::BaryJ),
                    (25, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x2914,
                    j: 0x2acc,
                    decision: 60,
                    commit: Commit::Eq(u32::MAX),
                    candidates: &[
                        (49, Meaning::T),
                        (27, Meaning::Hit),
                        (28, Meaning::Instance),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x294c, Field::Contribution),
                        (0x2978, Field::Base),
                        (0x29a8, Field::Geometry),
                        (0x2a84, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(1),
            },
            // The structure at table +0xc0 (s[20:23], loaded at 0x2ef4) from the probe's position,
            // on the lanes with no hit; the root pointer loaded at 0x2f6c. Entered at 0x2ff0 (from
            // 0x2fe4); 0x2fe8 only by the back edge from 0x3814; leaves to 0x3818, which puts EXEC
            // back. Node test at 0x329c. Instance mask: any bit of +48's top byte (0x3404): 0xff. The
            // cull multiplier at 0x357c is 0: no culling. The opacity bits are the constant 2
            // (0x3580): force non-opaque. A triangle is taken at 0 <= t < t max (0x361c, 0x362c).
            // The non-opaque path is code inside one block: it keeps the nearest front face's t in
            // v28 and commits a back face. The body runs from 0x3694 to the select at 0x36b0, which
            // takes the candidate's triangle pointer where the hit kind v50 is not 0xfe. Before the
            // body the walk has the kind from the denominator's sign in v50 and the instance's
            // counter-clockwise bit in v52, which the body XORs together. Committed: triangle
            // pointer v31, t max v16, cap flag v49. The candidate: t v46, the kind v50, the bit v52
            // (0: the query's front face holds the instance's winding), triangle pointer v29.
            // Nothing reads structure memory outside the walk but the root.
            Site {
                entry: 0x2ff0,
                exit: 0x3818,
                test: 0x329c,
                bottom: None,
                ray: [16, 34, 36, 43, 33, 35, 38],
                view: 0x2ef4,
                roots: &[0x2f6c],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(31, Meaning::Hit), (16, Meaning::CommittedTOrEntry), (49, Meaning::Zero)],
                loads: &[],
                body: Some(Body {
                    c: 0x3694,
                    j: 0x36b0,
                    decision: 50,
                    commit: Commit::Ne(0xfe),
                    candidates: &[
                        (46, Meaning::T),
                        (50, Meaning::HitKind),
                        (52, Meaning::Zero),
                        (29, Meaning::Hit),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[],
                }),
                uniform: &[],
                pair: None,
            },
            // The structure of site 4 again, on the lanes site 2 hit: the view load of site 4; the
            // root pointer loaded at 0x3974. Entered at 0x39f8 (from 0x39ec); 0x39f0 only by the back
            // edge from 0x421c; leaves to 0x4220, which puts EXEC back. Node test at 0x3ca4. Mask
            // 0xff (0x3e0c); no culling (0x3f88); force non-opaque (0x3f8c). As site 4: the body,
            // from 0x409c to the select at 0x40b8, keeps the nearest front face's t in v30 and
            // commits where the hit kind v52 is not 0xfe, a back face; it XORs the instance's
            // counter-clockwise bit v54 into the kind from the denominator's sign v52 itself.
            // Committed: triangle pointer v33, t max v28, cap flag v51. The candidate: t v48, the
            // kind v52, the bit v54 (0), triangle pointer v31.
            Site {
                entry: 0x39f8,
                exit: 0x4220,
                test: 0x3ca4,
                bottom: None,
                ray: [28, 36, 38, 45, 35, 37, 40],
                view: 0x2ef4,
                roots: &[0x3974],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(33, Meaning::Hit), (28, Meaning::CommittedTOrEntry), (51, Meaning::Zero)],
                loads: &[],
                body: Some(Body {
                    c: 0x409c,
                    j: 0x40b8,
                    decision: 52,
                    commit: Commit::Ne(0xfe),
                    candidates: &[
                        (48, Meaning::T),
                        (52, Meaning::HitKind),
                        (54, Meaning::Zero),
                        (31, Meaning::Hit),
                    ],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_TraceShadowRays_Checkerboard (wave32, 32-bit node tests: the top level walked by the
    // whole wave together, the bottom level per lane). Per thread one shadow ray from the
    // pixel's position towards the light; the code after X takes a committed triangle, or an
    // iteration count past 0xfffe, as shadowed, and keeps t for it (else -1000).
    Entry {
        hash: 0x559d_9f01_84e1_5fe3,
        stale: &[],
        sites: &[
            // Structure view at table +0x60 (s[4:7], loaded at 0x13d8); the root pointer loaded
            // at 0x143c from header +48 into a scalar (a root not above 0 skips the walk, 0x1460).
            // Entered at 0x14a8, the loop head, by falling in and by back edges from inside the
            // walk (0x204c, 0x20a8); leaves to 0x20b8. Top-level node test at 0x1500,
            // bottom-level node test at 0x1c28. Instance mask: +48 above 0x3fffffff (0x16f8):
            // 0xc0. The cull multiplier at 0x1ba0 is 1: cull back faces. The triangle path
            // commits without an opaque test (force opaque); a commit sets the lane's state to
            // done (0x1eb8, read at 0x1fe4): accept the first hit. A triangle is taken at
            // 0 <= t < t max (0x1e98, 0x1eb0): t min 0; it sets v17 to its node pointer (0
            // before the walk) and v15 to t. v24 counts iterations from 0 (0x14b8, 0x1c3c).
            Site {
                entry: 0x14a8,
                exit: 0x20b8,
                test: 0x1500,
                bottom: Some(0x1c28),
                ray: [15, 11, 14, 13, 28, 20, 59],
                view: 0x13d8,
                roots: &[0x143c],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[(17, Meaning::Hit), (24, Meaning::Zero), (15, Meaning::CommittedTOrEntry)],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_RTDistantShadowTraceTemporalUpsample4X32_Tiled (wave32, 32-bit node tests: the top
    // level walked by the whole wave together, the bottom level per lane). Per thread a shadow
    // ray towards the light against the first structure (site 1), then, for the lanes it left
    // unshadowed, one against the second structure (site 2). Each walk has a candidate body:
    // for a non-opaque candidate the record of the instance's contribution plus the geometry
    // index decides by its flags, then the alpha of a texture the geometry's record names is
    // tested at the hit's position; a commit ends the lane's walk. The console keeps the
    // top level's instance in SGPRs, one for the wave: on the host each lane's own
    // ([`super::Body::scalars`]).
    Entry {
        hash: 0x1782_9ac7_1aab_4e8d,
        stale: &[],
        sites: &[
            // Structure view at table +0x60 (s[56:59], loaded at 0x7ec); the root pointer
            // loaded at 0x88c from header +48 into s94 (a root not above 0 skips the walk,
            // 0x910). Entered at 0x970, the loop head; leaves to 0x17d8. Top-level node test
            // at 0x9d4, bottom-level at 0x1110. Instance mask: +48 above 0x3fffffff (0xbf0):
            // 0xc0. The cull multiplier at 0x1084 is 1: cull back faces. A triangle is a
            // candidate at v25 <= t < t max (0x1380, 0x1388); an opaque one (its geometry's
            // bit 0, the instance's flags) commits, a non-opaque one runs the body from
            // 0x13d8, whose v46 = -1 commits at 0x15dc. A commit sets v28 to the triangle's
            // pointer, v29 to the instance's (s94), v30 to t, and ends the lane's walk. v31
            // counts iterations from 0. After X the instance's +52 and +60 and the
            // triangle's +48 are read through v29 and v28.
            Site {
                entry: 0x970,
                exit: 0x17d8,
                test: 0x9d4,
                bottom: Some(0x1110),
                ray: [30, 19, 20, 21, 17, 18, 22],
                view: 0x7ec,
                roots: &[0x88c],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 25, test: 0x1380 },
                outputs: &[
                    (28, Meaning::Hit),
                    (29, Meaning::Instance),
                    (30, Meaning::CommittedTOrEntry),
                    (31, Meaning::Zero),
                ],
                loads: &[
                    (0x1830, Field::Contribution),
                    (0x1850, Field::Base),
                    (0x187c, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0x13d8,
                    j: 0x15dc,
                    decision: 46,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(48, Meaning::T), (33, Meaning::Hit)],
                    scalars: &[(94, Meaning::Instance), (12, Meaning::Instance), (13, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x140c, Field::Contribution),
                        (0x1444, Field::Base),
                        (0x1474, Field::Geometry),
                        (0x150c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Structure view at table +0x20 (s[56:59], loaded at 0x19c4); the root pointer
            // loaded at 0x1a28 into s81 (0x1a4c skips the walk). Entered at 0x1a98; leaves to
            // 0x28f0. Node tests at 0x1afc and 0x2238; mask 0xc0 (0x1d18); cull multiplier 1
            // (0x21ac). Candidate at v24 <= t < t max (0x24a8, 0x24b0); the body from 0x2500,
            // v45 = -1 commits at 0x2704; a commit sets v28 to the triangle's pointer and v26
            // to t and ends the walk. v30 counts iterations.
            Site {
                entry: 0x1a98,
                exit: 0x28f0,
                test: 0x1afc,
                bottom: Some(0x2238),
                ray: [26, 19, 20, 21, 17, 18, 22],
                view: 0x19c4,
                roots: &[0x1a28],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 24, test: 0x24a8 },
                outputs: &[
                    (28, Meaning::Hit),
                    (26, Meaning::CommittedTOrEntry),
                    (30, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x2500,
                    j: 0x2704,
                    decision: 45,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(47, Meaning::T), (32, Meaning::Hit)],
                    scalars: &[(81, Meaning::Instance), (12, Meaning::Instance), (13, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x2534, Field::Contribution),
                        (0x256c, Field::Base),
                        (0x259c, Field::Geometry),
                        (0x2634, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_RTDistantShadowTrace32_Tiled (wave32, 32-bit node tests, as
    // CS_RTDistantShadowTraceTemporalUpsample4X32_Tiled above): the same pair of shadow rays
    // against the two structures, twice (sites 1 and 2, then 3 and 4), each walk with the
    // same candidate body.
    Entry {
        hash: 0xa1b2_0bc4_7e3c_9597,
        stale: &[],
        sites: &[
            // Structure view at table +0x60 (s[80:83], loaded at 0x780; its words masked into
            // s[36:37] at 0x7b8); the root pointer loaded at 0x7f8 from header +48 into s92 (a
            // root not above 0 skips the walk, 0x874). Entered at 0x908, the loop head; leaves
            // to 0x1720. Top-level node test at 0x96c, bottom-level at 0x1050. Instance mask:
            // +48 above 0x3fffffff (0xb80): 0xc0. The cull multiplier at 0xfcc is 1: cull back
            // faces. A triangle is a candidate at v22 <= t < t max (0x12c0, 0x12c8); a
            // non-opaque one runs the body from 0x1318, whose v43 = -1 commits at 0x1524. A
            // commit sets v24 to the triangle's pointer, v25 to the instance's (s92), v27 to t,
            // and ends the lane's walk. v26 counts iterations from 0. After X the instance's
            // +52 and +60 and the triangle's +48 are read through v25 and v24.
            Site {
                entry: 0x908,
                exit: 0x1720,
                test: 0x96c,
                bottom: Some(0x1050),
                ray: [27, 12, 17, 18, 14, 15, 16],
                view: 0x780,
                roots: &[0x7f8],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 22, test: 0x12c0 },
                outputs: &[
                    (24, Meaning::Hit),
                    (25, Meaning::Instance),
                    (27, Meaning::CommittedTOrEntry),
                    (26, Meaning::Zero),
                ],
                loads: &[
                    (0x1778, Field::Contribution),
                    (0x1798, Field::Base),
                    (0x17c4, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0x1318,
                    j: 0x1524,
                    decision: 43,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(45, Meaning::T), (29, Meaning::Hit)],
                    scalars: &[(92, Meaning::Instance), (40, Meaning::Instance), (41, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x134c, Field::Contribution),
                        (0x1384, Field::Base),
                        (0x13b4, Field::Geometry),
                        (0x144c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Structure view at table +0x20 (s[76:79], loaded at 0x790); the root pointer
            // loaded at 0x1934 into s93 (0x1958 skips the walk). Entered at 0x19a0; leaves to
            // 0x27a8. Node tests at 0x1a04 and 0x20e8; mask 0xc0 (0x1c18); cull multiplier 1
            // (0x2064). Candidate at v20 <= t < t max (0x2358, 0x2360); the body from 0x23b0,
            // v42 = -1 commits at 0x25bc; a commit sets v25 to the triangle's pointer and v21
            // to t and ends the walk. v26 counts iterations.
            Site {
                entry: 0x19a0,
                exit: 0x27a8,
                test: 0x1a04,
                bottom: Some(0x20e8),
                ray: [21, 12, 17, 18, 14, 15, 16],
                view: 0x790,
                roots: &[0x1934],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 20, test: 0x2358 },
                outputs: &[
                    (25, Meaning::Hit),
                    (21, Meaning::CommittedTOrEntry),
                    (26, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x23b0,
                    j: 0x25bc,
                    decision: 42,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(44, Meaning::T), (28, Meaning::Hit)],
                    scalars: &[(93, Meaning::Instance), (40, Meaning::Instance), (41, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x23e4, Field::Contribution),
                        (0x241c, Field::Base),
                        (0x244c, Field::Geometry),
                        (0x24e4, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // The second pair, as the first. The view of site 1 (0x780); the root loaded at
            // 0x2c10 into s87. Entered at 0x2d18; leaves to 0x3b30. Node tests at 0x2d7c and
            // 0x3460; mask 0xc0 (0x2f90); cull multiplier 1 (0x33dc). Candidate at
            // v23 <= t < t max (0x36d0, 0x36d8); the body from 0x3728, v44 = -1 commits at
            // 0x3934; a commit sets v25 to the triangle's pointer, v26 to the instance's and
            // v28 to t. v27 counts iterations. After X the fields are read through v26 and v25.
            Site {
                entry: 0x2d18,
                exit: 0x3b30,
                test: 0x2d7c,
                bottom: Some(0x3460),
                ray: [28, 17, 18, 19, 14, 15, 16],
                view: 0x780,
                roots: &[0x2c10],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 23, test: 0x36d0 },
                outputs: &[
                    (25, Meaning::Hit),
                    (26, Meaning::Instance),
                    (28, Meaning::CommittedTOrEntry),
                    (27, Meaning::Zero),
                ],
                loads: &[
                    (0x3b88, Field::Contribution),
                    (0x3ba8, Field::Base),
                    (0x3bd4, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0x3728,
                    j: 0x3934,
                    decision: 44,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(46, Meaning::T), (30, Meaning::Hit)],
                    scalars: &[(87, Meaning::Instance), (16, Meaning::Instance), (17, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x375c, Field::Contribution),
                        (0x3794, Field::Base),
                        (0x37c4, Field::Geometry),
                        (0x385c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // The view of site 2 (0x790); the root loaded at 0x3d40 into s86. Entered at
            // 0x3db0; leaves to 0x4bb8. Node tests at 0x3e14 and 0x44f8; mask 0xc0 (0x4028);
            // cull multiplier 1 (0x4474). Candidate at v21 <= t < t max (0x4768, 0x4770); the
            // body from 0x47c0, v43 = -1 commits at 0x49cc; a commit sets v26 to the triangle's
            // pointer and v22 to t. v27 counts iterations.
            Site {
                entry: 0x3db0,
                exit: 0x4bb8,
                test: 0x3e14,
                bottom: Some(0x44f8),
                ray: [22, 17, 18, 19, 14, 15, 16],
                view: 0x790,
                roots: &[0x3d40],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 21, test: 0x4768 },
                outputs: &[
                    (26, Meaning::Hit),
                    (22, Meaning::CommittedTOrEntry),
                    (27, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x47c0,
                    j: 0x49cc,
                    decision: 43,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(45, Meaning::T), (29, Meaning::Hit)],
                    scalars: &[(86, Meaning::Instance), (16, Meaning::Instance), (17, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x47f4, Field::Contribution),
                        (0x482c, Field::Base),
                        (0x485c, Field::Geometry),
                        (0x48f4, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_RTDistantShadowTraceLeakPlugTemporalUpsample4X32_Tiled (wave32, 32-bit node tests):
    // a short ray towards the light that takes opaque triangles alone (site 1), then the
    // shadow ray against two structures (sites 2 and 3), each with the candidate body of
    // CS_RTDistantShadowTraceTemporalUpsample4X32_Tiled above.
    Entry {
        hash: 0xafee_a48b_bb99_13ad,
        stale: &[],
        sites: &[
            // Structure view at table +0xa0 (s[28:31], loaded at 0x830); the root pointer
            // loaded at 0x870 from header +48 into s67 (0x88c skips the walk). Entered at
            // 0x978; leaves to 0x15b8. Node tests at 0x9e4 and 0x1118. The ray's direction is
            // the wave's: x and z are copied from s61 and s60 inside the walk (0x9c0, 0x9c4).
            // Instance mask 0xc0 (0xc08). The cull multiplier at 0x108c is 0: no face is
            // culled. A triangle is tested only where its geometry's bit 0 or the instance's
            // flags make it opaque (0x1374, 0x139c): non-opaque ones are culled. A hit at
            // 0 <= t < t max (0x13c4, 0x13d0) sets v33 to the triangle's pointer and v36 to t,
            // and ends the lane's walk. v35 counts iterations from 0. v8, in whose lanes the
            // walk parks scalars (v_writelane_b32), is written at X (0x15b8) by every lane that
            // ran the walk before any read: listed as 0.
            Site {
                entry: 0x978,
                exit: 0x15b8,
                test: 0x9e4,
                bottom: Some(0x1118),
                ray: [36, 24, 30, 32, 41, 63, 44],
                view: 0x830,
                roots: &[0x870],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_NON_OPAQUE,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (33, Meaning::Hit),
                    (36, Meaning::CommittedTOrEntry),
                    (35, Meaning::Zero),
                    (8, Meaning::Zero),
                ],
                loads: &[],
                body: None,
                uniform: &[(41, 61), (44, 60)],
                pair: None,
            },
            // Structure view at table +0x60 (s[60:63], loaded at 0x160c); the root pointer
            // loaded at 0x1698 into s83. Entered at 0x1788; leaves to 0x25d8. Node tests at
            // 0x17e0 and 0x1f18; mask 0xc0 (0x1a00); cull multiplier 1 (0x1e88). Candidate at
            // v28 <= t < t max (0x2188, 0x2190); the body from 0x21e0, v52 = -1 commits at
            // 0x23dc; a commit sets v30 to the triangle's pointer, v34 to the instance's and
            // v38 to t. v35 counts iterations. After X the fields are read through v34 and v30.
            Site {
                entry: 0x1788,
                exit: 0x25d8,
                test: 0x17e0,
                bottom: Some(0x1f18),
                ray: [38, 21, 22, 23, 18, 19, 20],
                view: 0x160c,
                roots: &[0x1698],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 28, test: 0x2188 },
                outputs: &[
                    (30, Meaning::Hit),
                    (34, Meaning::Instance),
                    (38, Meaning::CommittedTOrEntry),
                    (35, Meaning::Zero),
                ],
                loads: &[
                    (0x2630, Field::Contribution),
                    (0x264c, Field::Base),
                    (0x267c, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0x21e0,
                    j: 0x23dc,
                    decision: 52,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (37, Meaning::Hit)],
                    scalars: &[(83, Meaning::Instance), (12, Meaning::Instance), (13, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x2214, Field::Contribution),
                        (0x224c, Field::Base),
                        (0x227c, Field::Geometry),
                        (0x230c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Structure view at table +0x20 (s[52:55], loaded at 0x27b8); the root pointer
            // loaded at 0x281c into s73. Entered at 0x2888; leaves to 0x36c8. Node tests at
            // 0x28e0 and 0x3018; mask 0xc0 (0x2b00); cull multiplier 1 (0x2f8c). Candidate at
            // v27 <= t < t max (0x3288, 0x3290); the body from 0x32e0, v51 = -1 commits at
            // 0x34dc; a commit sets v30 to the triangle's pointer and v25 to t. v35 counts
            // iterations.
            Site {
                entry: 0x2888,
                exit: 0x36c8,
                test: 0x28e0,
                bottom: Some(0x3018),
                ray: [25, 21, 22, 23, 18, 19, 20],
                view: 0x27b8,
                roots: &[0x281c],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 27, test: 0x3288 },
                outputs: &[
                    (30, Meaning::Hit),
                    (25, Meaning::CommittedTOrEntry),
                    (35, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x32e0,
                    j: 0x34dc,
                    decision: 51,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(53, Meaning::T), (37, Meaning::Hit)],
                    scalars: &[(73, Meaning::Instance), (12, Meaning::Instance), (13, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x3314, Field::Contribution),
                        (0x334c, Field::Base),
                        (0x337c, Field::Geometry),
                        (0x340c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_RTDistantShadowTraceLeakPlug32_Tiled (wave32, 32-bit node tests, as
    // CS_RTDistantShadowTraceLeakPlugTemporalUpsample4X32_Tiled above): the short ray that
    // takes opaque triangles alone (site 1), then the shadow ray against the two structures
    // for a pixel (sites 2 and 3) and for its neighbour (sites 4 and 5), each with the
    // candidate body.
    Entry {
        hash: 0xe8c9_6235_8d86_2e3f,
        stale: &[],
        sites: &[
            // Structure view at table +0xa0 (s[0:3], loaded at 0x7d0); the root pointer loaded
            // at 0x810 from header +48 into s67 (0x81c skips the walk). Entered at 0x908;
            // leaves to 0x1500. Node tests at 0x978 and 0x1060. The ray's direction is the
            // wave's, copied from s46, s45 and s74 inside the walk (0x95c, 0x94c, 0x954).
            // Instance mask 0xc0 (0xb90). The cull multiplier at 0xfdc is 0: no face is
            // culled. A triangle is tested only where it is opaque (0x12bc, 0x12e4):
            // non-opaque ones are culled. A hit at 0 <= t < t max (0x130c, 0x1318) sets v31 to
            // the triangle's pointer and v33 to t, and ends the lane's walk. v32 counts
            // iterations from 0. v12, in whose lanes the walk parks scalars
            // (v_writelane_b32), is written at X (0x1500) by every lane that ran the walk
            // before any read: listed as 0.
            Site {
                entry: 0x908,
                exit: 0x1500,
                test: 0x978,
                bottom: Some(0x1060),
                ray: [33, 17, 26, 29, 41, 37, 39],
                view: 0x7d0,
                roots: &[0x810],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_NON_OPAQUE,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (31, Meaning::Hit),
                    (33, Meaning::CommittedTOrEntry),
                    (32, Meaning::Zero),
                    (12, Meaning::Zero),
                ],
                loads: &[],
                body: None,
                uniform: &[(41, 46), (37, 45), (39, 74)],
                pair: None,
            },
            // Structure view at table +0x60 (s[80:83], loaded at 0x1554); the root pointer
            // loaded at 0x15c4 into s85. Entered at 0x16d0; leaves to 0x24e0. Node tests at
            // 0x1728 and 0x1e10; mask 0xc0 (0x1940); cull multiplier 1 (0x1d8c). Candidate at
            // v24 <= t < t max (0x2080, 0x2088); the body from 0x20d8, v48 = -1 commits at
            // 0x22e4; a commit sets v26 to the triangle's pointer, v27 to the instance's and
            // v32 to t. v31 counts iterations. After X the fields are read through v27 and v26.
            // v29, in whose lanes the walk parks scalars, is written after X (0x24f8, 0x26b0)
            // by every lane that ran the walk before any read: listed as 0.
            Site {
                entry: 0x16d0,
                exit: 0x24e0,
                test: 0x1728,
                bottom: Some(0x1e10),
                ray: [32, 18, 19, 20, 14, 15, 16],
                view: 0x1554,
                roots: &[0x15c4],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 24, test: 0x2080 },
                outputs: &[
                    (26, Meaning::Hit),
                    (27, Meaning::Instance),
                    (32, Meaning::CommittedTOrEntry),
                    (31, Meaning::Zero),
                    (29, Meaning::Zero),
                ],
                loads: &[
                    (0x2538, Field::Contribution),
                    (0x2558, Field::Base),
                    (0x2584, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0x20d8,
                    j: 0x22e4,
                    decision: 48,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(50, Meaning::T), (34, Meaning::Hit)],
                    scalars: &[(85, Meaning::Instance), (40, Meaning::Instance), (41, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x210c, Field::Contribution),
                        (0x2144, Field::Base),
                        (0x2174, Field::Geometry),
                        (0x220c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Structure view at table +0x20 (s[76:79], loaded at 0x1564); the root pointer
            // loaded at 0x26f4 into s86. Entered at 0x2760; leaves to 0x3560. Node tests at
            // 0x27b8 and 0x2ea0; mask 0xc0 (0x29d0); cull multiplier 1 (0x2e1c). Candidate at
            // v23 <= t < t max (0x3110, 0x3118); the body from 0x3168, v47 = -1 commits at
            // 0x3374; a commit sets v29 to the triangle's pointer and v21 to t. v31 counts
            // iterations. v28, in whose lanes the walk parks scalars, is written at X (0x358c)
            // by every lane that ran the walk before any read: listed as 0.
            Site {
                entry: 0x2760,
                exit: 0x3560,
                test: 0x27b8,
                bottom: Some(0x2ea0),
                ray: [21, 18, 19, 20, 14, 15, 16],
                view: 0x1564,
                roots: &[0x26f4],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 23, test: 0x3110 },
                outputs: &[
                    (29, Meaning::Hit),
                    (21, Meaning::CommittedTOrEntry),
                    (31, Meaning::Zero),
                    (28, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x3168,
                    j: 0x3374,
                    decision: 47,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(49, Meaning::T), (33, Meaning::Hit)],
                    scalars: &[(86, Meaning::Instance), (40, Meaning::Instance), (41, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x319c, Field::Contribution),
                        (0x31d4, Field::Base),
                        (0x3204, Field::Geometry),
                        (0x329c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // The neighbour's pair, as sites 2 and 3. The view of site 2 (0x1554); the root
            // loaded at 0x39cc into s83. Entered at 0x3ad0; leaves to 0x48d8. Node tests at
            // 0x3b28 and 0x4208; mask 0xc0 (0x3d38); cull multiplier 1 (0x4180). Candidate at
            // v23 <= t < t max (0x4478, 0x4480); the body from 0x44d0, v47 = -1 commits at
            // 0x46dc; a commit sets v25 to the triangle's pointer, v29 to the instance's and
            // v31 to t. v30 counts iterations. After X the fields are read through v29 and v25.
            Site {
                entry: 0x3ad0,
                exit: 0x48d8,
                test: 0x3b28,
                bottom: Some(0x4208),
                ray: [31, 17, 18, 19, 14, 15, 16],
                view: 0x1554,
                roots: &[0x39cc],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 23, test: 0x4478 },
                outputs: &[
                    (25, Meaning::Hit),
                    (29, Meaning::Instance),
                    (31, Meaning::CommittedTOrEntry),
                    (30, Meaning::Zero),
                ],
                loads: &[
                    (0x4930, Field::Contribution),
                    (0x494c, Field::Base),
                    (0x497c, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0x44d0,
                    j: 0x46dc,
                    decision: 47,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(49, Meaning::T), (33, Meaning::Hit)],
                    scalars: &[(83, Meaning::Instance), (16, Meaning::Instance), (17, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x4504, Field::Contribution),
                        (0x453c, Field::Base),
                        (0x456c, Field::Geometry),
                        (0x4600, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // The view of site 3 (0x1564); the root loaded at 0x4ae8 into s82. Entered at
            // 0x4b50; leaves to 0x5950. Node tests at 0x4ba8 and 0x5290; mask 0xc0 (0x4dc0);
            // cull multiplier 1 (0x5208). Candidate at v21 <= t < t max (0x5500, 0x5508); the
            // body from 0x5558, v46 = -1 commits at 0x5764; a commit sets v28 to the triangle's
            // pointer and v22 to t. v30 counts iterations. v27, in whose lanes the walk parks
            // scalars, is written at X (0x595c) by every lane that ran the walk before any
            // read: listed as 0.
            Site {
                entry: 0x4b50,
                exit: 0x5950,
                test: 0x4ba8,
                bottom: Some(0x5290),
                ray: [22, 17, 18, 19, 14, 15, 16],
                view: 0x1564,
                roots: &[0x4ae8],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 21, test: 0x5500 },
                outputs: &[
                    (28, Meaning::Hit),
                    (22, Meaning::CommittedTOrEntry),
                    (30, Meaning::Zero),
                    (27, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x5558,
                    j: 0x5764,
                    decision: 46,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(48, Meaning::T), (32, Meaning::Hit)],
                    scalars: &[(82, Meaning::Instance), (16, Meaning::Instance), (17, Meaning::Instance)],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0x558c, Field::Contribution),
                        (0x55c4, Field::Base),
                        (0x55f4, Field::Geometry),
                        (0x5688, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar (wave32, 64-bit node tests): the V-buffer
    // of traced hits. Seven walks: six over the views at table +0x20 (s[24:27], loaded at 0x5fc) and
    // +0x80 (s[28:31], loaded at 0x604), each with the alpha-test body, and a last one over the view at
    // +0xe0. In the first six the instance mask is the low byte of s52 (read once at 0x46c) against
    // +48's top byte, back faces are culled (the cull multiplier is 1), and a triangle is taken at
    // 0 <= t < t max. Each body reads its descriptors through the first lane of a waterfall loop
    // (`own`), and its t, hit kind, pointers and barycentrics are the candidate's. A walk stops at
    // the pass cap (cb +0x1ac); the query has no cap, so the cap flag or the pass count it leaves is 0.
    //
    // After the exits, four blocks (after sites 1 and 3, and those sites 2 and 5 and sites 4 and 6
    // share) read the committed hit: instance +52, +60 and triangle +48 as in the bodies; then, where
    // the pointer's kind is a triangle's (`4 > pointer & 7`), triangle +60 (where the vertices lie
    // among the node's slots, which only addresses the vertex loads), bottom level +60 (the scale and
    // frame of quantised vertices: 0, none) and the triangle's three vertices, for its geometric
    // normal; a register set to all ones at that block's end marks the lanes that ran it, which then
    // read the instance's three rows (+0, +16, +32) to turn the normal; last instance +112 and the
    // primitive index. The vertex load whose slot comes from the order byte's bits 1:0 is vertex 1,
    // the one from bits 3:2 vertex 2, the one from the constant 0x10218 vertex 0.
    Entry {
        hash: 0x6d7f_e774_5ab9_c6d8,
        stale: &[],
        sites: &[
            // Site 1: view +0x20; the root pointer loaded at 0x834. E 0xb88, X 0x1c00, node test at 0xdf4;
            // mask at 0xf30, cull at 0x10a8, t at 0x113c and 0x114c. The body runs from 0x11c0 (after
            // the opacity test at 0x11b4) to the select at 0x1a8c, which commits where v64 is all ones.
            // Committed: triangle pointer v32, instance pointer v37, t max v22, hit kind v31, the
            // barycentrics v29 and v30; v33 is the cap flag. The candidate: t v52, kind v62, pointers
            // v25 and v35, barycentrics v60 and v61.
            Site {
                entry: 0xb88,
                exit: 0x1c00,
                test: 0xdf4,
                bottom: None,
                ray: [22, 38, 39, 41, 42, 43, 49],
                view: 0x5fc,
                roots: &[0x834],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0x0,
                mask_from: Some(52),
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (32, Meaning::Hit),
                    (37, Meaning::Instance),
                    (22, Meaning::CommittedTOrEntry),
                    (31, Meaning::HitKind),
                    (29, Meaning::BaryI),
                    (30, Meaning::BaryJ),
                    (33, Meaning::Zero),
                ],
                loads: &[
                    (0x1ca8, Field::Contribution),
                    (0x1cd8, Field::Base),
                    (0x1d08, Field::Geometry),
                    (0x1d54, Field::Base),
                    (0x1d84, Field::Geometry),
                    (0x1dd0, Field::Base),
                    (0x1e04, Field::Base),
                    (0x1ea0, Field::Frame),
                    (0x1ee0, Field::Vertex(1)),
                    (0x1ee8, Field::Vertex(0)),
                    (0x1ef0, Field::Vertex(2)),
                    (0x210c, Field::Row(0)),
                    (0x2120, Field::Row(1)),
                    (0x212c, Field::Row(2)),
                    (0x21ac, Field::InstanceIndex),
                    (0x21d8, Field::Base),
                    (0x2220, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x11c0,
                    j: 0x1a8c,
                    decision: 64,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(52, Meaning::T), (62, Meaning::HitKind), (25, Meaning::Hit), (35, Meaning::Instance), (60, Meaning::BaryI), (61, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[],
                    loads: &[
                        (0x11f4, Field::Contribution),
                        (0x1220, Field::Base),
                        (0x1250, Field::Geometry),
                        (0x12f4, Field::InstanceId),
                        (0x13b0, Field::InstanceId),
                        (0x1400, Field::Base),
                        (0x1430, Field::Geometry),
                        (0x1490, Field::Base),
                        (0x14d8, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: view +0x80; root at 0x2458. E 0x2530, X 0x36d0, node test at 0x278c; mask at
            // 0x28c8, cull at 0x2a40, t at 0x2ad4 and 0x2ae4. Body 0x2b58 (opacity test 0x2b4c) to the
            // select at 0x355c on v70. Committed: pointers v33 and v37, t max v39, kind v32,
            // barycentrics v28 and v29; v38 is the pass count. The candidate: t v57, kind v67, pointers
            // v21 and v41, barycentrics v65 and v66. Its lanes go on to the block after site 5's exit
            // (0x73fc on), whose loads are listed here.
            Site {
                entry: 0x2530,
                exit: 0x36d0,
                test: 0x278c,
                bottom: None,
                ray: [39, 43, 44, 46, 47, 48, 55],
                view: 0x604,
                roots: &[0x2458],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0x0,
                mask_from: Some(52),
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (33, Meaning::Hit),
                    (37, Meaning::Instance),
                    (39, Meaning::CommittedTOrEntry),
                    (32, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (29, Meaning::BaryJ),
                    (38, Meaning::Zero),
                ],
                loads: &[
                    (0x73fc, Field::Contribution),
                    (0x742c, Field::Base),
                    (0x7460, Field::Geometry),
                    (0x74a8, Field::Base),
                    (0x74dc, Field::Geometry),
                    (0x7520, Field::Base),
                    (0x7560, Field::Frame),
                    (0x7568, Field::Base),
                    (0x7640, Field::Vertex(1)),
                    (0x765c, Field::Vertex(0)),
                    (0x7664, Field::Vertex(2)),
                    (0x7874, Field::Row(0)),
                    (0x788c, Field::Row(1)),
                    (0x7898, Field::Row(2)),
                    (0x7918, Field::InstanceIndex),
                    (0x7944, Field::Base),
                    (0x798c, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x2b58,
                    j: 0x355c,
                    decision: 70,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(57, Meaning::T), (67, Meaning::HitKind), (21, Meaning::Hit), (41, Meaning::Instance), (65, Meaning::BaryI), (66, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[],
                    loads: &[
                        (0x2b8c, Field::Contribution),
                        (0x2bb8, Field::Base),
                        (0x2be8, Field::Geometry),
                        (0x2c84, Field::InstanceId),
                        (0x2d0c, Field::Base),
                        (0x2d54, Field::Primitive),
                        (0x2dd4, Field::InstanceId),
                        (0x2e70, Field::InstanceId),
                        (0x2ec0, Field::Base),
                        (0x2ef0, Field::Geometry),
                        (0x2f4c, Field::Base),
                        (0x2f98, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: Some(4),
            },
            // Site 3: view +0x20; root at 0xab8. E 0x3818, X 0x47a0, node test at 0x3a84; mask at
            // 0x3bc0, cull at 0x3d38, t at 0x3dcc and 0x3ddc. Body 0x3e50 (opacity test 0x3e44) to the
            // select at 0x462c on v64. Committed: pointers v31 and v33, t max v22, kind v30,
            // barycentrics v28 and v29; v32 is the cap flag. The candidate: t v51, kind v61, pointers
            // v25 and v35, barycentrics v59 and v60.
            Site {
                entry: 0x3818,
                exit: 0x47a0,
                test: 0x3a84,
                bottom: None,
                ray: [22, 37, 39, 40, 41, 42, 48],
                view: 0x5fc,
                roots: &[0xab8],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0x0,
                mask_from: Some(52),
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (31, Meaning::Hit),
                    (33, Meaning::Instance),
                    (22, Meaning::CommittedTOrEntry),
                    (30, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (29, Meaning::BaryJ),
                    (32, Meaning::Zero),
                ],
                loads: &[
                    (0x4848, Field::Contribution),
                    (0x4878, Field::Base),
                    (0x48a8, Field::Geometry),
                    (0x48f4, Field::Base),
                    (0x4924, Field::Geometry),
                    (0x4970, Field::Base),
                    (0x49a4, Field::Frame),
                    (0x49ac, Field::Base),
                    (0x4a80, Field::Vertex(1)),
                    (0x4a88, Field::Vertex(0)),
                    (0x4a98, Field::Vertex(2)),
                    (0x4ca8, Field::Row(0)),
                    (0x4cbc, Field::Row(1)),
                    (0x4cc8, Field::Row(2)),
                    (0x4d48, Field::InstanceIndex),
                    (0x4d74, Field::Base),
                    (0x4dbc, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x3e50,
                    j: 0x462c,
                    decision: 64,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(51, Meaning::T), (61, Meaning::HitKind), (25, Meaning::Hit), (35, Meaning::Instance), (59, Meaning::BaryI), (60, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[],
                    loads: &[
                        (0x3e84, Field::Contribution),
                        (0x3eb0, Field::Base),
                        (0x3ee0, Field::Geometry),
                        (0x3fb0, Field::Base),
                        (0x3ff8, Field::Primitive),
                        (0x460c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 4: view +0x80; root at 0x4ff4. E 0x50c8, X 0x6160, node test at 0x5324. Body 0x56f0
            // to the select at 0x5fec on v71. Committed: pointers v33 and v37, t max v38, kind v32,
            // barycentrics v28 and v29; v36 is the pass count. The candidate: t v56, kind v66, pointers
            // v21 and v40, barycentrics v64 and v65. Its lanes go on to the block after site 6's exit
            // (0x8a50 on), whose loads are listed here.
            Site {
                entry: 0x50c8,
                exit: 0x6160,
                test: 0x5324,
                bottom: None,
                ray: [38, 42, 44, 45, 46, 48, 53],
                view: 0x604,
                roots: &[0x4ff4],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0x0,
                mask_from: Some(52),
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (33, Meaning::Hit),
                    (37, Meaning::Instance),
                    (38, Meaning::CommittedTOrEntry),
                    (32, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (29, Meaning::BaryJ),
                    (36, Meaning::Zero),
                ],
                loads: &[
                    (0x8a50, Field::Contribution),
                    (0x8a80, Field::Base),
                    (0x8ab4, Field::Geometry),
                    (0x8afc, Field::Base),
                    (0x8b30, Field::Geometry),
                    (0x8b7c, Field::Base),
                    (0x8bc0, Field::Frame),
                    (0x8bc8, Field::Base),
                    (0x8c9c, Field::Vertex(1)),
                    (0x8ca4, Field::Vertex(0)),
                    (0x8cb8, Field::Vertex(2)),
                    (0x8ec8, Field::Row(0)),
                    (0x8ee0, Field::Row(1)),
                    (0x8eec, Field::Row(2)),
                    (0x8f6c, Field::InstanceIndex),
                    (0x8f98, Field::Base),
                    (0x8fe0, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x56f0,
                    j: 0x5fec,
                    decision: 71,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(56, Meaning::T), (66, Meaning::HitKind), (21, Meaning::Hit), (40, Meaning::Instance), (64, Meaning::BaryI), (65, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[],
                    loads: &[
                        (0x5724, Field::Contribution),
                        (0x5750, Field::Base),
                        (0x5780, Field::Geometry),
                        (0x5854, Field::Base),
                        (0x589c, Field::Primitive),
                        (0x5e9c, Field::Base),
                        (0x5ee4, Field::Primitive),
                        (0x5f64, Field::InstanceId),
                        (0x5fcc, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(5),
            },
            // Site 5: view +0x20; root at 0x37a8. E 0x62a8, X 0x7320, node test at 0x6504. Body 0x68d0
            // to the select at 0x71ac on v67. Committed: pointers v33 and v37, t max v40, kind v32,
            // barycentrics v28 and v29; v38 is the pass count. The candidate: t v55, kind v65, pointers
            // v39 and v41, barycentrics v63 and v64.
            Site {
                entry: 0x62a8,
                exit: 0x7320,
                test: 0x6504,
                bottom: None,
                ray: [40, 42, 43, 49, 50, 51, 52],
                view: 0x5fc,
                roots: &[0x37a8],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0x0,
                mask_from: Some(52),
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (33, Meaning::Hit),
                    (37, Meaning::Instance),
                    (40, Meaning::CommittedTOrEntry),
                    (32, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (29, Meaning::BaryJ),
                    (38, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x68d0,
                    j: 0x71ac,
                    decision: 67,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(55, Meaning::T), (65, Meaning::HitKind), (39, Meaning::Hit), (41, Meaning::Instance), (63, Meaning::BaryI), (64, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[],
                    loads: &[
                        (0x6904, Field::Contribution),
                        (0x6930, Field::Base),
                        (0x6960, Field::Geometry),
                        (0x6a3c, Field::InstanceId),
                        (0x6ac0, Field::InstanceId),
                        (0x6b10, Field::Base),
                        (0x6b40, Field::Geometry),
                        (0x6ba0, Field::Base),
                        (0x6be8, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: Some(1),
            },
            // Site 6: view +0x20; root at 0x6238. E 0x79d8, X 0x8970, node test at 0x7c34. Body 0x8000
            // to the select at 0x87fc on v67. Committed: pointers v33 and v37, t max v40, kind v32,
            // barycentrics v28 and v29; v36 is the pass count. The candidate: t v54, kind v64, pointers
            // v38 and v41, barycentrics v62 and v63.
            Site {
                entry: 0x79d8,
                exit: 0x8970,
                test: 0x7c34,
                bottom: None,
                ray: [40, 46, 47, 48, 49, 50, 51],
                view: 0x5fc,
                roots: &[0x6238],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0x0,
                mask_from: Some(52),
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (33, Meaning::Hit),
                    (37, Meaning::Instance),
                    (40, Meaning::CommittedTOrEntry),
                    (32, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (29, Meaning::BaryJ),
                    (36, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x8000,
                    j: 0x87fc,
                    decision: 67,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (64, Meaning::HitKind), (38, Meaning::Hit), (41, Meaning::Instance), (62, Meaning::BaryI), (63, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[],
                    loads: &[
                        (0x8034, Field::Contribution),
                        (0x8060, Field::Base),
                        (0x8090, Field::Geometry),
                        (0x8160, Field::Base),
                        (0x81a8, Field::Primitive),
                        (0x87ac, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: Some(3),
            },
            // Site 7: the view at table +0xe0 (s[12:15], loaded at 0xa274); root at 0xa2f4. E 0xa338, X
            // 0xaab8, node test at 0xa5a4. Instance mask 0xff; no culling (the multiplier at 0xa850 is
            // 0); force non-opaque. As 3592's site 7: the body, from 0xa954 to the select at 0xa968,
            // keeps the nearest front face's t in v13 and commits where the hit kind v53 is not 0xfe,
            // a back face; it XORs the instance's counter-clockwise bit v55 into the kind from the
            // denominator's sign. Committed: triangle pointer v20, t max v12, cap flag v52. The
            // candidate: t v49, the kind v53, the bit v55 (0), triangle pointer v16. Nothing reads
            // structure memory outside the walk but the root.
            Site {
                entry: 0xa338,
                exit: 0xaab8,
                test: 0xa5a4,
                bottom: None,
                ray: [12, 31, 33, 39, 30, 32, 38],
                view: 0xa274,
                roots: &[0xa2f4],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (20, Meaning::Hit),
                    (12, Meaning::CommittedTOrEntry),
                    (52, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0xa954,
                    j: 0xa968,
                    decision: 53,
                    commit: Commit::Ne(0xfe),
                    candidates: &[(49, Meaning::T), (53, Meaning::HitKind), (55, Meaning::Zero), (16, Meaning::Hit)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_TraceShadowRays_Half (wave32, 32-bit node tests: the top level walked by the whole wave
    // together, the bottom level per lane). Per thread a shadow ray towards the light, flags
    // accept-first and cull-back, instance mask 0xd5. Each trace is two walks, of which a wave runs
    // one: over the structure the light's record names by a slot of the view heap
    // ([`super::Site::heap`]), or, where that slot is 0, over the pass's view at table +0x60. Each
    // walk has a candidate body (for a non-opaque candidate: the record of the instance's
    // contribution plus the geometry index decides by its flags, the instance id is matched against
    // the light's owner, then the alpha of the geometry's texture is tested at the hit), with the
    // top level's instance in SGPRs, one for the wave on the console and each lane's own on the
    // host ([`super::Body::scalars`]). After X the instance's +52 and +60 and the triangle's +48
    // are read through the committed pointers, then the instance's +60 and the triangle's primitive
    // index.
    Entry {
        hash: 0x002e_93a6_cc2a_a355,
        stale: &[],
        sites: &[
            // Site 1: the structure in the light's slot of the view heap (the view loaded at
            // 0x1ce8, s[24:27], at a register offset); the root pointer loaded at 0x1d4c from
            // header +48 into s94 (a root not above 0 skips the walk). Entered at 0x1db0, the loop
            // head; leaves to 0x7230. Top-level node test at 0x1e08, bottom-level at 0x2568.
            // Instance mask 0xd5 (0x1fec); the cull multiplier at 0x24cc is 1: cull back faces. A
            // triangle is a candidate at v25 <= t < t max (0x27d0, 0x27d8); a non-opaque one runs
            // the body from 0x2858, whose v60 = -1 commits at 0x4550; a commit ends the lane's
            // walk. Committed: triangle pointer v29, instance pointer v32, t max v20, hit kind v39,
            // barycentrics v28 and v27; v31 counts iterations (capped at 0xffff, 0x468c). The
            // candidate: t v54, kind v57, triangle pointer v38, barycentrics v55 and v56; the body
            // also compares the committed hit kind with 0xfe (its value at E: nothing is
            // committed while a body runs). The scalars are the instance's pointer (s94) and pieces
            // of its address (s0, s28, s29). The other zero outputs (v33, v47, v51, v54) are
            // scratch the walk leaves, which the code after X writes before it reads in ways the
            // lane conditions cannot follow.
            Site {
                entry: 0x1db0,
                exit: 0x7230,
                test: 0x1e08,
                bottom: Some(0x2568),
                ray: [20, 17, 18, 19, 21, 22, 23],
                view: 0x1ce8,
                roots: &[0x1d4c],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: true,
                tmin: Tmin::Reg { reg: 25, test: 0x27d0 },
                outputs: &[
                    (29, Meaning::Hit),
                    (32, Meaning::Instance),
                    (20, Meaning::CommittedTOrEntry),
                    (39, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (27, Meaning::BaryJ),
                    (31, Meaning::Zero),
                    (33, Meaning::Zero),
                    (47, Meaning::Zero),
                    (51, Meaning::Zero),
                    (54, Meaning::Zero),
                ],
                loads: &[
                    (0x72b8, Field::Contribution),
                    (0x72e4, Field::Base),
                    (0x7314, Field::Geometry),
                    (0x7468, Field::Base),
                    (0x74b4, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x2858,
                    j: 0x4550,
                    decision: 60,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (57, Meaning::HitKind), (38, Meaning::Hit), (55, Meaning::BaryI), (56, Meaning::BaryJ)],
                    scalars: &[(94, Meaning::Instance), (0, Meaning::Instance), (28, Meaning::Instance), (29, Meaning::Instance)],
                    own: false,
                    committed: &[39],
                    loads: &[
                        (0x2888, Field::Contribution),
                        (0x28c4, Field::Base),
                        (0x28f4, Field::Geometry),
                        (0x292c, Field::InstanceId),
                        (0x2a0c, Field::Base),
                        (0x2a3c, Field::Geometry),
                        (0x2aa8, Field::Base),
                        (0x2af0, Field::Primitive),
                        (0x37bc, Field::Base),
                        (0x37ec, Field::Geometry),
                        (0x3858, Field::Base),
                        (0x38a0, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: the pass's view at table +0x60 (s[24:27], loaded at 0x4780); the root pointer
            // loaded at 0x47e0 from header +48 into s94 (a root not above 0 skips the walk).
            // Entered at 0x4848, the loop head; leaves to 0x75e0. Top-level node test at 0x48a0,
            // bottom-level at 0x5000. Instance mask 0xd5 (0x4a84); the cull multiplier at 0x4f64 is
            // 1: cull back faces. A triangle is a candidate at v25 <= t < t max (0x5268, 0x5270); a
            // non-opaque one runs the body from 0x52f0, whose v60 = -1 commits at 0x6fe8; a commit
            // ends the lane's walk. Committed: triangle pointer v29, instance pointer v34, t max
            // v20, hit kind v39, barycentrics v28 and v27; v31 counts iterations (capped at 0xffff,
            // 0x712c). The candidate: t v54, kind v57, triangle pointer v38, barycentrics v55 and
            // v56; the body also compares the committed hit kind with 0xfe (its value at E:
            // nothing is committed while a body runs). The scalars are the instance's pointer (s94)
            // and pieces of its address (s0, s28, s29). The other zero outputs (v33, v47, v51, v54)
            // are scratch the walk leaves, which the code after X writes before it reads in ways
            // the lane conditions cannot follow.
            Site {
                entry: 0x4848,
                exit: 0x75e0,
                test: 0x48a0,
                bottom: Some(0x5000),
                ray: [20, 17, 18, 19, 21, 22, 23],
                view: 0x4780,
                roots: &[0x47e0],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 25, test: 0x5268 },
                outputs: &[
                    (29, Meaning::Hit),
                    (34, Meaning::Instance),
                    (20, Meaning::CommittedTOrEntry),
                    (39, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (27, Meaning::BaryJ),
                    (31, Meaning::Zero),
                    (33, Meaning::Zero),
                    (47, Meaning::Zero),
                    (51, Meaning::Zero),
                    (54, Meaning::Zero),
                ],
                loads: &[
                    (0x7668, Field::Contribution),
                    (0x7694, Field::Base),
                    (0x76c4, Field::Geometry),
                    (0x7818, Field::Base),
                    (0x7864, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x52f0,
                    j: 0x6fe8,
                    decision: 60,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (57, Meaning::HitKind), (38, Meaning::Hit), (55, Meaning::BaryI), (56, Meaning::BaryJ)],
                    scalars: &[(94, Meaning::Instance), (0, Meaning::Instance), (28, Meaning::Instance), (29, Meaning::Instance)],
                    own: false,
                    committed: &[39],
                    loads: &[
                        (0x5320, Field::Contribution),
                        (0x535c, Field::Base),
                        (0x538c, Field::Geometry),
                        (0x53c4, Field::InstanceId),
                        (0x54a4, Field::Base),
                        (0x54d4, Field::Geometry),
                        (0x5540, Field::Base),
                        (0x5588, Field::Primitive),
                        (0x6254, Field::Base),
                        (0x6284, Field::Geometry),
                        (0x62f0, Field::Base),
                        (0x6338, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_TraceShadowRays_Quarter (wave32, 32-bit node tests: the top level walked by the whole wave
    // together, the bottom level per lane). Per thread a shadow ray towards the light, flags
    // accept-first and cull-back, instance mask 0xd5. Each trace is two walks, of which a wave runs
    // one: over the structure the light's record names by a slot of the view heap
    // ([`super::Site::heap`]), or, where that slot is 0, over the pass's view at table +0x60. Each
    // walk has a candidate body (for a non-opaque candidate: the record of the instance's
    // contribution plus the geometry index decides by its flags, the instance id is matched against
    // the light's owner, then the alpha of the geometry's texture is tested at the hit), with the
    // top level's instance in SGPRs, one for the wave on the console and each lane's own on the
    // host ([`super::Body::scalars`]). After X the instance's +52 and +60 and the triangle's +48
    // are read through the committed pointers, then the instance's +60 and the triangle's primitive
    // index. A loop of four passes after the traces writes one register of a group per pass, in
    // every lane, through selects on the pass number that keep the register in the other passes;
    // the instance pointer's register is one of the group ([`super::Entry::stale`]).
    Entry {
        hash: 0x0e64_f14f_ae06_0d04,
        stale: &[(0xa7cc, 34)],
        sites: &[
            // Site 1: the structure in the light's slot of the view heap (the view loaded at
            // 0x1d90, s[32:35], at a register offset); the root pointer loaded at 0x1df4 from
            // header +48 into s92 (a root not above 0 skips the walk). Entered at 0x1e58, the loop
            // head; leaves to 0x72e8. Top-level node test at 0x1eb0, bottom-level at 0x260c.
            // Instance mask 0xd5 (0x2090); the cull multiplier at 0x256c is 1: cull back faces. A
            // triangle is a candidate at v29 <= t < t max (0x2870, 0x2878); a non-opaque one runs
            // the body from 0x28f8, whose v64 = -1 commits at 0x4600; a commit ends the lane's
            // walk. Committed: triangle pointer v33, instance pointer v34, t max v28, hit kind v43,
            // barycentrics v32 and v31; v36 counts iterations (capped at 0xffff, 0x4744). The
            // candidate: t v58, kind v61, triangle pointer v42, barycentrics v59 and v60; the body
            // also compares the committed hit kind with 0xfe (its value at E: nothing is
            // committed while a body runs). The scalars are the instance's pointer (s92) and pieces
            // of its address (s14, s40, s41). The other zero outputs (v37, v41, v42, v44, v46, v47,
            // v48, v49, v58, v63) are scratch the walk leaves, which the code after X writes before
            // it reads in ways the lane conditions cannot follow.
            Site {
                entry: 0x1e58,
                exit: 0x72e8,
                test: 0x1eb0,
                bottom: Some(0x260c),
                ray: [28, 21, 22, 23, 24, 25, 26],
                view: 0x1d90,
                roots: &[0x1df4],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: true,
                tmin: Tmin::Reg { reg: 29, test: 0x2870 },
                outputs: &[
                    (33, Meaning::Hit),
                    (34, Meaning::Instance),
                    (28, Meaning::CommittedTOrEntry),
                    (43, Meaning::HitKind),
                    (32, Meaning::BaryI),
                    (31, Meaning::BaryJ),
                    (36, Meaning::Zero),
                    (37, Meaning::Zero),
                    (41, Meaning::Zero),
                    (42, Meaning::Zero),
                    (44, Meaning::Zero),
                    (46, Meaning::Zero),
                    (47, Meaning::Zero),
                    (48, Meaning::Zero),
                    (49, Meaning::Zero),
                    (58, Meaning::Zero),
                    (63, Meaning::Zero),
                ],
                loads: &[
                    (0x7370, Field::Contribution),
                    (0x739c, Field::Base),
                    (0x73cc, Field::Geometry),
                    (0x7520, Field::Base),
                    (0x756c, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x28f8,
                    j: 0x4600,
                    decision: 64,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(58, Meaning::T), (61, Meaning::HitKind), (42, Meaning::Hit), (59, Meaning::BaryI), (60, Meaning::BaryJ)],
                    scalars: &[(92, Meaning::Instance), (14, Meaning::Instance), (40, Meaning::Instance), (41, Meaning::Instance)],
                    own: false,
                    committed: &[43],
                    loads: &[
                        (0x2928, Field::Contribution),
                        (0x2964, Field::Base),
                        (0x2994, Field::Geometry),
                        (0x29cc, Field::InstanceId),
                        (0x2aac, Field::Base),
                        (0x2adc, Field::Geometry),
                        (0x2b48, Field::Base),
                        (0x2b90, Field::Primitive),
                        (0x3864, Field::Base),
                        (0x3894, Field::Geometry),
                        (0x3900, Field::Base),
                        (0x3948, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: the pass's view at table +0x60 (s[32:35], loaded at 0x4838); the root pointer
            // loaded at 0x4898 from header +48 into s92 (a root not above 0 skips the walk).
            // Entered at 0x4900, the loop head; leaves to 0x7698. Top-level node test at 0x4958,
            // bottom-level at 0x50b4. Instance mask 0xd5 (0x4b38); the cull multiplier at 0x5014 is
            // 1: cull back faces. A triangle is a candidate at v29 <= t < t max (0x5318, 0x5320); a
            // non-opaque one runs the body from 0x53a0, whose v64 = -1 commits at 0x70a8; a commit
            // ends the lane's walk. Committed: triangle pointer v33, instance pointer v34, t max
            // v28, hit kind v43, barycentrics v32 and v31; v36 counts iterations (capped at 0xffff,
            // 0x71e4). The candidate: t v58, kind v61, triangle pointer v42, barycentrics v59 and
            // v60; the body also compares the committed hit kind with 0xfe (its value at E:
            // nothing is committed while a body runs). The scalars are the instance's pointer (s92)
            // and pieces of its address (s14, s40, s41). The other zero outputs (v41, v42, v44,
            // v46, v47, v48, v49, v58, v63) are scratch the walk leaves, which the code after X
            // writes before it reads in ways the lane conditions cannot follow.
            Site {
                entry: 0x4900,
                exit: 0x7698,
                test: 0x4958,
                bottom: Some(0x50b4),
                ray: [28, 21, 22, 23, 24, 25, 26],
                view: 0x4838,
                roots: &[0x4898],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 29, test: 0x5318 },
                outputs: &[
                    (33, Meaning::Hit),
                    (34, Meaning::Instance),
                    (28, Meaning::CommittedTOrEntry),
                    (43, Meaning::HitKind),
                    (32, Meaning::BaryI),
                    (31, Meaning::BaryJ),
                    (36, Meaning::Zero),
                    (41, Meaning::Zero),
                    (42, Meaning::Zero),
                    (44, Meaning::Zero),
                    (46, Meaning::Zero),
                    (47, Meaning::Zero),
                    (48, Meaning::Zero),
                    (49, Meaning::Zero),
                    (58, Meaning::Zero),
                    (63, Meaning::Zero),
                ],
                loads: &[
                    (0x7720, Field::Contribution),
                    (0x774c, Field::Base),
                    (0x777c, Field::Geometry),
                    (0x78d0, Field::Base),
                    (0x791c, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x53a0,
                    j: 0x70a8,
                    decision: 64,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(58, Meaning::T), (61, Meaning::HitKind), (42, Meaning::Hit), (59, Meaning::BaryI), (60, Meaning::BaryJ)],
                    scalars: &[(92, Meaning::Instance), (14, Meaning::Instance), (40, Meaning::Instance), (41, Meaning::Instance)],
                    own: false,
                    committed: &[43],
                    loads: &[
                        (0x53d0, Field::Contribution),
                        (0x540c, Field::Base),
                        (0x543c, Field::Geometry),
                        (0x5474, Field::InstanceId),
                        (0x5554, Field::Base),
                        (0x5584, Field::Geometry),
                        (0x55f0, Field::Base),
                        (0x5638, Field::Primitive),
                        (0x630c, Field::Base),
                        (0x633c, Field::Geometry),
                        (0x63a8, Field::Base),
                        (0x63f0, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_TraceShadowRays_Eighth (wave32, 32-bit node tests: the top level walked by the whole wave
    // together, the bottom level per lane). Per thread a shadow ray towards the light, flags
    // accept-first and cull-back, instance mask 0xd5. Each trace is two walks, of which a wave runs
    // one: over the structure the light's record names by a slot of the view heap
    // ([`super::Site::heap`]), or, where that slot is 0, over the pass's view at table +0x60. Each
    // walk has a candidate body (for a non-opaque candidate: the record of the instance's
    // contribution plus the geometry index decides by its flags, the instance id is matched against
    // the light's owner, then the alpha of the geometry's texture is tested at the hit), with the
    // top level's instance in SGPRs, one for the wave on the console and each lane's own on the
    // host ([`super::Body::scalars`]). After X the instance's +52 and +60 and the triangle's +48
    // are read through the committed pointers, then the instance's +60 and the triangle's primitive
    // index. A loop of four passes after the traces writes one register of a group per pass, in
    // every lane, through selects on the pass number that keep the register in the other passes;
    // here unrolled in two halves, and the registers of the instance pointer and of the candidate's
    // triangle pointer are of the group ([`super::Entry::stale`]).
    Entry {
        hash: 0x96cc_b14e_f981_fd85,
        stale: &[(0xc3a0, 41), (0xc638, 36), (0xc6e0, 41), (0xc940, 36)],
        sites: &[
            // Site 1: the structure in the light's slot of the view heap (the view loaded at
            // 0x1de8, s[36:39], at a register offset); the root pointer loaded at 0x1e4c from
            // header +48 into s94 (a root not above 0 skips the walk). Entered at 0x1ea8, the loop
            // head; leaves to 0x7330. Top-level node test at 0x1f08, bottom-level at 0x2658.
            // Instance mask 0xd5 (0x20e8); the cull multiplier at 0x25bc is 1: cull back faces. A
            // triangle is a candidate at v31 <= t < t max (0x28c0, 0x28c8); a non-opaque one runs
            // the body from 0x2948, whose v63 = -1 commits at 0x4650; a commit ends the lane's
            // walk. Committed: triangle pointer v35, instance pointer v36, t max v30, hit kind v42,
            // barycentrics v34 and v33; v38 counts iterations (capped at 0xffff, 0x4794). The
            // candidate: t v57, kind v60, triangle pointer v41, barycentrics v58 and v59; the body
            // also compares the committed hit kind with 0xfe (its value at E: nothing is
            // committed while a body runs). The scalars are the instance's pointer (s94) and pieces
            // of its address (s0, s56, s57). The other zero outputs (v40, v41, v43, v44, v45, v46,
            // v47, v49, v51, v53, v55, v56, v57, v58, v59, v60) are scratch the walk leaves, which
            // the code after X writes before it reads in ways the lane conditions cannot follow.
            Site {
                entry: 0x1ea8,
                exit: 0x7330,
                test: 0x1f08,
                bottom: Some(0x2658),
                ray: [30, 23, 24, 25, 26, 27, 28],
                view: 0x1de8,
                roots: &[0x1e4c],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: true,
                tmin: Tmin::Reg { reg: 31, test: 0x28c0 },
                outputs: &[
                    (35, Meaning::Hit),
                    (36, Meaning::Instance),
                    (30, Meaning::CommittedTOrEntry),
                    (42, Meaning::HitKind),
                    (34, Meaning::BaryI),
                    (33, Meaning::BaryJ),
                    (38, Meaning::Zero),
                    (40, Meaning::Zero),
                    (41, Meaning::Zero),
                    (43, Meaning::Zero),
                    (44, Meaning::Zero),
                    (45, Meaning::Zero),
                    (46, Meaning::Zero),
                    (47, Meaning::Zero),
                    (49, Meaning::Zero),
                    (51, Meaning::Zero),
                    (53, Meaning::Zero),
                    (55, Meaning::Zero),
                    (56, Meaning::Zero),
                    (57, Meaning::Zero),
                    (58, Meaning::Zero),
                    (59, Meaning::Zero),
                    (60, Meaning::Zero),
                ],
                loads: &[
                    (0x73b8, Field::Contribution),
                    (0x73e4, Field::Base),
                    (0x7414, Field::Geometry),
                    (0x7568, Field::Base),
                    (0x75b4, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x2948,
                    j: 0x4650,
                    decision: 63,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(57, Meaning::T), (60, Meaning::HitKind), (41, Meaning::Hit), (58, Meaning::BaryI), (59, Meaning::BaryJ)],
                    scalars: &[(94, Meaning::Instance), (0, Meaning::Instance), (56, Meaning::Instance), (57, Meaning::Instance)],
                    own: false,
                    committed: &[42],
                    loads: &[
                        (0x2978, Field::Contribution),
                        (0x29b4, Field::Base),
                        (0x29e4, Field::Geometry),
                        (0x2a1c, Field::InstanceId),
                        (0x2afc, Field::Base),
                        (0x2b2c, Field::Geometry),
                        (0x2b98, Field::Base),
                        (0x2be0, Field::Primitive),
                        (0x38b4, Field::Base),
                        (0x38e4, Field::Geometry),
                        (0x3950, Field::Base),
                        (0x3998, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: the pass's view at table +0x60 (s[36:39], loaded at 0x4888); the root pointer
            // loaded at 0x48e8 from header +48 into s94 (a root not above 0 skips the walk).
            // Entered at 0x4948, the loop head; leaves to 0x76e0. Top-level node test at 0x49a8,
            // bottom-level at 0x50f8. Instance mask 0xd5 (0x4b88); the cull multiplier at 0x505c is
            // 1: cull back faces. A triangle is a candidate at v31 <= t < t max (0x5360, 0x5368); a
            // non-opaque one runs the body from 0x53e8, whose v63 = -1 commits at 0x70f0; a commit
            // ends the lane's walk. Committed: triangle pointer v35, instance pointer v36, t max
            // v30, hit kind v42, barycentrics v34 and v33; v38 counts iterations (capped at 0xffff,
            // 0x722c). The candidate: t v57, kind v60, triangle pointer v41, barycentrics v58 and
            // v59; the body also compares the committed hit kind with 0xfe (its value at E:
            // nothing is committed while a body runs). The scalars are the instance's pointer (s94)
            // and pieces of its address (s0, s56, s57). The other zero outputs (v40, v41, v43, v44,
            // v45, v46, v47, v49, v51, v53, v55, v56, v57, v58, v59, v60) are scratch the walk
            // leaves, which the code after X writes before it reads in ways the lane conditions
            // cannot follow.
            Site {
                entry: 0x4948,
                exit: 0x76e0,
                test: 0x49a8,
                bottom: Some(0x50f8),
                ray: [30, 23, 24, 25, 26, 27, 28],
                view: 0x4888,
                roots: &[0x48e8],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 31, test: 0x5360 },
                outputs: &[
                    (35, Meaning::Hit),
                    (36, Meaning::Instance),
                    (30, Meaning::CommittedTOrEntry),
                    (42, Meaning::HitKind),
                    (34, Meaning::BaryI),
                    (33, Meaning::BaryJ),
                    (38, Meaning::Zero),
                    (40, Meaning::Zero),
                    (41, Meaning::Zero),
                    (43, Meaning::Zero),
                    (44, Meaning::Zero),
                    (45, Meaning::Zero),
                    (46, Meaning::Zero),
                    (47, Meaning::Zero),
                    (49, Meaning::Zero),
                    (51, Meaning::Zero),
                    (53, Meaning::Zero),
                    (55, Meaning::Zero),
                    (56, Meaning::Zero),
                    (57, Meaning::Zero),
                    (58, Meaning::Zero),
                    (59, Meaning::Zero),
                    (60, Meaning::Zero),
                ],
                loads: &[
                    (0x7768, Field::Contribution),
                    (0x7794, Field::Base),
                    (0x77c4, Field::Geometry),
                    (0x7918, Field::Base),
                    (0x7964, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x53e8,
                    j: 0x70f0,
                    decision: 63,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(57, Meaning::T), (60, Meaning::HitKind), (41, Meaning::Hit), (58, Meaning::BaryI), (59, Meaning::BaryJ)],
                    scalars: &[(94, Meaning::Instance), (0, Meaning::Instance), (56, Meaning::Instance), (57, Meaning::Instance)],
                    own: false,
                    committed: &[42],
                    loads: &[
                        (0x5418, Field::Contribution),
                        (0x5454, Field::Base),
                        (0x5484, Field::Geometry),
                        (0x54bc, Field::InstanceId),
                        (0x559c, Field::Base),
                        (0x55cc, Field::Geometry),
                        (0x5638, Field::Base),
                        (0x5680, Field::Primitive),
                        (0x6354, Field::Base),
                        (0x6384, Field::Geometry),
                        (0x63f0, Field::Base),
                        (0x6438, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_TraceShadowRays_FullAdaptive (wave32, 32-bit node tests: the top level walked by the whole
    // wave together, the bottom level per lane). Per thread a shadow ray towards the light, flags
    // accept-first and cull-back, instance mask 0xd5. Each trace is two walks, of which a wave runs
    // one: over the structure the light's record names by a slot of the view heap
    // ([`super::Site::heap`]), or, where that slot is 0, over the pass's view at table +0x60. Each
    // walk has a candidate body (for a non-opaque candidate: the record of the instance's
    // contribution plus the geometry index decides by its flags, the instance id is matched against
    // the light's owner, then the alpha of the geometry's texture is tested at the hit), with the
    // top level's instance in SGPRs, one for the wave on the console and each lane's own on the
    // host ([`super::Body::scalars`]). After X the instance's +52 and +60 and the triangle's +48
    // are read through the committed pointers (sites 1 and 2 also the instance's +60 and the
    // triangle's primitive index). Two traces, each with its two walks: sites 1 and 2, then sites 3
    // and 4, a second ray whose barycentrics are not kept.
    Entry {
        hash: 0xdbdb_f362_9872_7135,
        stale: &[],
        sites: &[
            // Site 1: the structure in the light's slot of the view heap (the view loaded at
            // 0x1dc0, s[16:19], at a register offset); the root pointer loaded at 0x1e0c from
            // header +48 into s79 (a root not above 0 skips the walk). Entered at 0x1e88, the loop
            // head; leaves to 0x7480. Top-level node test at 0x1ee0, bottom-level at 0x2650.
            // Instance mask 0xd5 (0x20c4); the cull multiplier at 0x25ac is 1: cull back faces. A
            // triangle is a candidate at v26 <= t < t max (0x28b8, 0x28c0); a non-opaque one runs
            // the body from 0x2938, whose v60 = -1 commits at 0x46e8; a commit ends the lane's
            // walk. Committed: triangle pointer v30, instance pointer v31, t max v21, hit kind v14,
            // barycentrics v29 and v28; v34 counts iterations (capped at 0xffff, 0x4824). The
            // candidate: t v54, kind v57, triangle pointer v39, barycentrics v55 and v56; the body
            // also compares the committed hit kind with 0xfe (its value at E: nothing is
            // committed while a body runs). The scalars are the instance's pointer (s79) and pieces
            // of its address (s20, s21). The other zero outputs (v55) are scratch the walk leaves,
            // which the code after X writes before it reads in ways the lane conditions cannot
            // follow.
            Site {
                entry: 0x1e88,
                exit: 0x7480,
                test: 0x1ee0,
                bottom: Some(0x2650),
                ray: [21, 15, 18, 20, 22, 23, 24],
                view: 0x1dc0,
                roots: &[0x1e0c],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: true,
                tmin: Tmin::Reg { reg: 26, test: 0x28b8 },
                outputs: &[
                    (30, Meaning::Hit),
                    (31, Meaning::Instance),
                    (21, Meaning::CommittedTOrEntry),
                    (14, Meaning::HitKind),
                    (29, Meaning::BaryI),
                    (28, Meaning::BaryJ),
                    (34, Meaning::Zero),
                    (55, Meaning::Zero),
                ],
                loads: &[
                    (0x750c, Field::Contribution),
                    (0x7538, Field::Base),
                    (0x7568, Field::Geometry),
                    (0x76dc, Field::Base),
                    (0x7728, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x2938,
                    j: 0x46e8,
                    decision: 60,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (57, Meaning::HitKind), (39, Meaning::Hit), (55, Meaning::BaryI), (56, Meaning::BaryJ)],
                    scalars: &[(79, Meaning::Instance), (20, Meaning::Instance), (21, Meaning::Instance)],
                    own: false,
                    committed: &[14],
                    loads: &[
                        (0x2968, Field::Contribution),
                        (0x29ac, Field::Base),
                        (0x29dc, Field::Geometry),
                        (0x2a2c, Field::InstanceId),
                        (0x2b0c, Field::Base),
                        (0x2b3c, Field::Geometry),
                        (0x2bb0, Field::Base),
                        (0x2bf8, Field::Primitive),
                        (0x3904, Field::Base),
                        (0x3934, Field::Geometry),
                        (0x39a8, Field::Base),
                        (0x39f0, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: the pass's view at table +0x60 (s[24:27], loaded at 0x12e8); the root pointer
            // loaded at 0x4958 from header +48 into s79 (a root not above 0 skips the walk).
            // Entered at 0x49d8, the loop head; leaves to 0x7868. Top-level node test at 0x4a30,
            // bottom-level at 0x51a0. Instance mask 0xd5 (0x4c14); the cull multiplier at 0x50fc is
            // 1: cull back faces. A triangle is a candidate at v26 <= t < t max (0x5408, 0x5410); a
            // non-opaque one runs the body from 0x5488, whose v60 = -1 commits at 0x7238; a commit
            // ends the lane's walk. Committed: triangle pointer v30, instance pointer v32, t max
            // v21, hit kind v14, barycentrics v29 and v28; v35 counts iterations (capped at 0xffff,
            // 0x7374). The candidate: t v54, kind v57, triangle pointer v39, barycentrics v55 and
            // v56; the body also compares the committed hit kind with 0xfe (its value at E:
            // nothing is committed while a body runs). The scalars are the instance's pointer (s79)
            // and pieces of its address (s20, s21). The other zero outputs (v34, v55) are scratch
            // the walk leaves, which the code after X writes before it reads in ways the lane
            // conditions cannot follow.
            Site {
                entry: 0x49d8,
                exit: 0x7868,
                test: 0x4a30,
                bottom: Some(0x51a0),
                ray: [21, 15, 18, 20, 22, 23, 24],
                view: 0x12e8,
                roots: &[0x4958],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 26, test: 0x5408 },
                outputs: &[
                    (30, Meaning::Hit),
                    (32, Meaning::Instance),
                    (21, Meaning::CommittedTOrEntry),
                    (14, Meaning::HitKind),
                    (29, Meaning::BaryI),
                    (28, Meaning::BaryJ),
                    (35, Meaning::Zero),
                    (34, Meaning::Zero),
                    (55, Meaning::Zero),
                ],
                loads: &[
                    (0x78f4, Field::Contribution),
                    (0x7920, Field::Base),
                    (0x7950, Field::Geometry),
                    (0x7ac4, Field::Base),
                    (0x7b10, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x5488,
                    j: 0x7238,
                    decision: 60,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (57, Meaning::HitKind), (39, Meaning::Hit), (55, Meaning::BaryI), (56, Meaning::BaryJ)],
                    scalars: &[(79, Meaning::Instance), (20, Meaning::Instance), (21, Meaning::Instance)],
                    own: false,
                    committed: &[14],
                    loads: &[
                        (0x54b8, Field::Contribution),
                        (0x54fc, Field::Base),
                        (0x552c, Field::Geometry),
                        (0x557c, Field::InstanceId),
                        (0x565c, Field::Base),
                        (0x568c, Field::Geometry),
                        (0x5700, Field::Base),
                        (0x5748, Field::Primitive),
                        (0x6454, Field::Base),
                        (0x6484, Field::Geometry),
                        (0x64f8, Field::Base),
                        (0x6540, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 3: the structure in the light's slot of the view heap (the view loaded at
            // 0xa1f4, s[16:19], at a register offset); the root pointer loaded at 0xa240 from
            // header +48 into s50 (a root not above 0 skips the walk). Entered at 0xa2b0, the loop
            // head; leaves to 0xf850. Top-level node test at 0xa308, bottom-level at 0xaa64.
            // Instance mask 0xd5 (0xa4e4); the cull multiplier at 0xa9c4 is 1: cull back faces. A
            // triangle is a candidate at v28 <= t < t max (0xacc8, 0xacd0); a non-opaque one runs
            // the body from 0xad50, whose v60 = -1 commits at 0xcb00; a commit ends the lane's
            // walk. Committed: triangle pointer v30, instance pointer v32, t max v23, hit kind v14;
            // v34 counts iterations (capped at 0xffff, 0xcc34). The candidate: t v54, kind v55,
            // triangle pointer v39, barycentrics v57 and v56; the body also compares the committed
            // hit kind with 0xfe (its value at E: nothing is committed while a body runs).
            // The scalars are the instance's pointer (s50) and pieces of its address (s14, s24,
            // s25). The other zero outputs (v55) are scratch the walk leaves, which the code after
            // X writes before it reads in ways the lane conditions cannot follow.
            Site {
                entry: 0xa2b0,
                exit: 0xf850,
                test: 0xa308,
                bottom: Some(0xaa64),
                ray: [23, 20, 21, 22, 24, 25, 26],
                view: 0xa1f4,
                roots: &[0xa240],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: true,
                tmin: Tmin::Reg { reg: 28, test: 0xacc8 },
                outputs: &[
                    (30, Meaning::Hit),
                    (32, Meaning::Instance),
                    (23, Meaning::CommittedTOrEntry),
                    (14, Meaning::HitKind),
                    (34, Meaning::Zero),
                    (55, Meaning::Zero),
                ],
                loads: &[
                    (0xf8d4, Field::Contribution),
                    (0xf8f8, Field::Base),
                    (0xf92c, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0xad50,
                    j: 0xcb00,
                    decision: 60,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (55, Meaning::HitKind), (39, Meaning::Hit), (57, Meaning::BaryI), (56, Meaning::BaryJ)],
                    scalars: &[(50, Meaning::Instance), (14, Meaning::Instance), (24, Meaning::Instance), (25, Meaning::Instance)],
                    own: false,
                    committed: &[14],
                    loads: &[
                        (0xad80, Field::Contribution),
                        (0xadbc, Field::Base),
                        (0xadec, Field::Geometry),
                        (0xae2c, Field::InstanceId),
                        (0xaf1c, Field::Base),
                        (0xaf4c, Field::Geometry),
                        (0xafc0, Field::Base),
                        (0xb008, Field::Primitive),
                        (0xbd1c, Field::Base),
                        (0xbd4c, Field::Geometry),
                        (0xbdc0, Field::Base),
                        (0xbe08, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 4: the pass's view at table +0x60 (s[24:27], the load site 2 lists, loaded at
            // 0x12e8); the root pointer loaded at 0xcd64 from header +48 into s50 (a root not above
            // 0 skips the walk). Entered at 0xcdd8, the loop head; leaves to 0xfb78. Top-level node
            // test at 0xce30, bottom-level at 0xd58c. Instance mask 0xd5 (0xd00c); the cull
            // multiplier at 0xd4ec is 1: cull back faces. A triangle is a candidate at v28 <= t < t
            // max (0xd7f0, 0xd7f8); a non-opaque one runs the body from 0xd878, whose v60 = -1
            // commits at 0xf628; a commit ends the lane's walk. Committed: triangle pointer v30,
            // instance pointer v31, t max v23, hit kind v14; v35 counts iterations (capped at
            // 0xffff, 0xf754). The candidate: t v54, kind v55, triangle pointer v39, barycentrics
            // v57 and v56; the body also compares the committed hit kind with 0xfe (the body at E's
            // value: nothing is committed while a body runs). The scalars are the instance's
            // pointer (s50) and pieces of its address (s1, s22, s23). The other zero outputs (v34,
            // v55) are scratch the walk leaves, which the code after X writes before it reads in
            // ways the lane conditions cannot follow.
            Site {
                entry: 0xcdd8,
                exit: 0xfb78,
                test: 0xce30,
                bottom: Some(0xd58c),
                ray: [23, 20, 21, 22, 24, 25, 26],
                view: 0x12e8,
                roots: &[0xcd64],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 28, test: 0xd7f0 },
                outputs: &[
                    (30, Meaning::Hit),
                    (31, Meaning::Instance),
                    (23, Meaning::CommittedTOrEntry),
                    (14, Meaning::HitKind),
                    (35, Meaning::Zero),
                    (34, Meaning::Zero),
                    (55, Meaning::Zero),
                ],
                loads: &[
                    (0xfbfc, Field::Contribution),
                    (0xfc20, Field::Base),
                    (0xfc54, Field::Geometry),
                ],
                body: Some(Body {
                    c: 0xd878,
                    j: 0xf628,
                    decision: 60,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(54, Meaning::T), (55, Meaning::HitKind), (39, Meaning::Hit), (57, Meaning::BaryI), (56, Meaning::BaryJ)],
                    scalars: &[(50, Meaning::Instance), (1, Meaning::Instance), (22, Meaning::Instance), (23, Meaning::Instance)],
                    own: false,
                    committed: &[14],
                    loads: &[
                        (0xd8a8, Field::Contribution),
                        (0xd8e4, Field::Base),
                        (0xd914, Field::Geometry),
                        (0xd954, Field::InstanceId),
                        (0xda44, Field::Base),
                        (0xda74, Field::Geometry),
                        (0xdae8, Field::Base),
                        (0xdb30, Field::Primitive),
                        (0xe844, Field::Base),
                        (0xe874, Field::Geometry),
                        (0xe8e8, Field::Base),
                        (0xe930, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CS_TraceShadowRays_Full (wave64, 64-bit node tests: each lane walks alone, its stack in LDS).
    // The full-resolution sibling of the four above: per thread a shadow ray towards the light,
    // flags accept-first and cull-back, instance mask 0xd5, over the structure in the light's slot
    // of the view heap (site 1) or, where that slot is 0, the pass's view at table +0x60 (site 2).
    // Each walk has the same candidate body, which here reads its descriptors through the first
    // lane of waterfall loops (`own`). The walk restores the ray (which the bottom level turns into
    // the instance's space) from registers it does not write. A walk stops at 0xfffe iterations,
    // counted in a scalar, and then sets a flag register to all ones; the query has no cap, so the
    // flag is 0.
    Entry {
        hash: 0x07c9_3bfb_77fe_cebb,
        stale: &[],
        sites: &[
            // Site 1: the structure in the light's slot of the view heap (the view loaded at 0x1d44
            // at a register offset); the root pointer loaded at 0x1dc0 from header +48. Entered at
            // 0x1e08 from outside (the back edges enter eight bytes before, at the AND that narrows
            // EXEC to the lanes still walking); leaves to 0x4398, which sets EXEC again. Node test
            // at 0x2070; instance mask 0xd5 (0x21b4); the cull multiplier at 0x232c is 1. A
            // triangle is a candidate at v27 <= t < t max (0x23d0, 0x23e0); a non-opaque one runs
            // the body from 0x2450 (after the opacity test at 0x2448) to the select at 0x4224,
            // which commits where v65 is all ones; a commit ends the lane's walk. Committed:
            // triangle pointer v32, instance pointer v33, t max v22, hit kind v37, barycentrics v31
            // and v30; v53 is the cap flag. The candidate: t v50, kind v61, pointers v34 and v36,
            // barycentrics v59 and v60; the body also compares the committed hit kind with 0xfe
            // (its value at E). v51 and v58 are scratch the code after X writes before it reads.
            Site {
                entry: 0x1e08,
                exit: 0x4398,
                test: 0x2070,
                bottom: None,
                ray: [22, 39, 41, 47, 38, 40, 42],
                view: 0x1d44,
                roots: &[0x1dc0],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: true,
                tmin: Tmin::Reg { reg: 27, test: 0x23d0 },
                outputs: &[
                    (32, Meaning::Hit),
                    (33, Meaning::Instance),
                    (22, Meaning::CommittedTOrEntry),
                    (37, Meaning::HitKind),
                    (31, Meaning::BaryI),
                    (30, Meaning::BaryJ),
                    (53, Meaning::Zero),
                    (51, Meaning::Zero),
                    (58, Meaning::Zero),
                ],
                loads: &[
                    (0x4410, Field::Contribution),
                    (0x443c, Field::Base),
                    (0x446c, Field::Geometry),
                    (0x45d8, Field::Base),
                    (0x4624, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x2450,
                    j: 0x4224,
                    decision: 65,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(50, Meaning::T), (61, Meaning::HitKind), (34, Meaning::Hit), (36, Meaning::Instance), (59, Meaning::BaryI), (60, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[37],
                    loads: &[
                        (0x2484, Field::Contribution),
                        (0x24b8, Field::Base),
                        (0x24e8, Field::Geometry),
                        (0x2518, Field::InstanceId),
                        (0x2610, Field::Base),
                        (0x2640, Field::Geometry),
                        (0x26a4, Field::Base),
                        (0x26f0, Field::Primitive),
                        (0x3458, Field::Base),
                        (0x3488, Field::Geometry),
                        (0x34ec, Field::Base),
                        (0x3538, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: the pass's view at table +0x60 (loaded at 0x4748); the root pointer loaded at
            // 0x47c4 from header +48. Entered at 0x4808 from outside (the back edges enter eight
            // bytes before, at the AND that narrows EXEC to the lanes still walking); leaves to
            // 0x6d98, which sets EXEC again. Node test at 0x4a70; instance mask 0xd5 (0x4bb4); the
            // cull multiplier at 0x4d2c is 1. A triangle is a candidate at v27 <= t < t max
            // (0x4dd0, 0x4de0); a non-opaque one runs the body from 0x4e50 (after the opacity test
            // at 0x4e48) to the select at 0x6c24, which commits where v65 is all ones; a commit
            // ends the lane's walk. Committed: triangle pointer v32, instance pointer v33, t max
            // v22, hit kind v37, barycentrics v31 and v30; v53 is the cap flag. The candidate: t
            // v50, kind v61, pointers v34 and v35, barycentrics v59 and v60; the body also compares
            // the committed hit kind with 0xfe (its value at E). v51 and v58 are scratch the code
            // after X writes before it reads.
            Site {
                entry: 0x4808,
                exit: 0x6d98,
                test: 0x4a70,
                bottom: None,
                ray: [22, 39, 41, 47, 38, 40, 42],
                view: 0x4748,
                roots: &[0x47c4],
                flags: ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 27, test: 0x4dd0 },
                outputs: &[
                    (32, Meaning::Hit),
                    (33, Meaning::Instance),
                    (22, Meaning::CommittedTOrEntry),
                    (37, Meaning::HitKind),
                    (31, Meaning::BaryI),
                    (30, Meaning::BaryJ),
                    (53, Meaning::Zero),
                    (51, Meaning::Zero),
                    (58, Meaning::Zero),
                ],
                loads: &[
                    (0x6e10, Field::Contribution),
                    (0x6e3c, Field::Base),
                    (0x6e6c, Field::Geometry),
                    (0x6fd8, Field::Base),
                    (0x7024, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x4e50,
                    j: 0x6c24,
                    decision: 65,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(50, Meaning::T), (61, Meaning::HitKind), (34, Meaning::Hit), (35, Meaning::Instance), (59, Meaning::BaryI), (60, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[37],
                    loads: &[
                        (0x4e84, Field::Contribution),
                        (0x4eb8, Field::Base),
                        (0x4ee8, Field::Geometry),
                        (0x4f18, Field::InstanceId),
                        (0x5010, Field::Base),
                        (0x5040, Field::Geometry),
                        (0x50a4, Field::Base),
                        (0x50f0, Field::Primitive),
                        (0x5e58, Field::Base),
                        (0x5e88, Field::Geometry),
                        (0x5eec, Field::Base),
                        (0x5f38, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // CollisionRaytraced (wave64, 64-bit node tests): per thread one ray against the view at table
    // +0x60, for its nearest hit: no ray flag (the cull multiplier at 0x28f0 is 0, and a commit
    // does not end the walk), the instance mask the low byte of s41 (0x2770), t min 0.
    Entry {
        hash: 0xcaf9_6a32_2914_5fa6,
        stale: &[],
        sites: &[
            // The view loaded at 0x227c; the root pointer at 0x233c from header +48. Entered at
            // 0x23c8 from outside (the back edge enters eight bytes before); leaves to 0x3210,
            // which sets EXEC again. Node test at 0x2630. A triangle is a candidate at 0 <= t < t
            // max (0x2984, 0x2994); a non-opaque one runs the body from 0x29e8 (after the opacity
            // test at 0x29dc; its descriptors read through the first lane of waterfall loops,
            // `own`) to the select at 0x30a4, which commits where v69 is all ones. Committed:
            // triangle pointer v43, instance pointer v44, t max v42, barycentrics v39 and v40; v57
            // is the cap flag (all ones past 0xfffe iterations, which the query never has: 0). The
            // candidate: t v59, pointers v34 and v35, barycentrics v67 and v68. After X the
            // committed pointers give the instance's +52, +60 and +112 and the triangle's +48 and
            // primitive index.
            Site {
                entry: 0x23c8,
                exit: 0x3210,
                test: 0x2630,
                bottom: None,
                ray: [42, 46, 48, 51, 45, 47, 49],
                view: 0x227c,
                roots: &[0x233c],
                flags: 0,
                mask: 0x0,
                mask_from: Some(41),
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (43, Meaning::Hit),
                    (44, Meaning::Instance),
                    (42, Meaning::CommittedTOrEntry),
                    (39, Meaning::BaryI),
                    (40, Meaning::BaryJ),
                    (57, Meaning::Zero),
                ],
                loads: &[
                    (0x32a0, Field::Contribution),
                    (0x32cc, Field::Base),
                    (0x32fc, Field::Geometry),
                    (0x3348, Field::Base),
                    (0x3378, Field::Geometry),
                    (0x33c4, Field::InstanceIndex),
                    (0x33f4, Field::Base),
                    (0x3434, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0x29e8,
                    j: 0x30a4,
                    decision: 69,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(59, Meaning::T), (34, Meaning::Hit), (35, Meaning::Instance), (67, Meaning::BaryI), (68, Meaning::BaryJ)],
                    scalars: &[],
                    own: true,
                    committed: &[],
                    loads: &[
                        (0x2a1c, Field::Contribution),
                        (0x2a48, Field::Base),
                        (0x2a78, Field::Geometry),
                        (0x2b08, Field::Base),
                        (0x2b50, Field::Primitive),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // DeferredGather_Shared (wave64, 64-bit node tests): per thread one ray for its nearest hit,
    // from the position moved a ten-thousandth of the direction along it, t max v17 (10000 where it
    // is negative). The walk keeps a short stack in LDS and has no candidate body: every triangle
    // hit in range is committed (force opaque), and the walk goes on for a nearer one.
    Entry {
        hash: 0xbe1e_7049_f0bd_75d0,
        stale: &[],
        sites: &[
            // The view at table +0x20, loaded at 0x610; the root pointer at 0x6b4 from header +48.
            // Entered at 0x710 from 0x704 (0x708, which puts EXEC back, is reached only by the back
            // edge from 0xeac); leaves to 0xeb0, which sets EXEC again. Node test at 0x988.
            // Instance mask: +48 above 0x3fffffff (0xaf4), mask 0xc0. The cull multiplier at 0xc68
            // is 1: cull back faces. A triangle is committed at 0 <= t < t max (0xd04, 0xd14) with
            // no opacity test. Committed: triangle pointer v21, instance pointer v23, t max v17,
            // hit kind v18, barycentrics v19 and v20. v37 is the cap flag: all ones where the
            // walk's passes reach the count the constant buffer gives (0x8d0), which the query,
            // with no passes, never does: 0. After X the committed pointers give the instance's +60
            // and +112 and the triangle's +48 and primitive index.
            Site {
                entry: 0x710,
                exit: 0xeb0,
                test: 0x988,
                bottom: None,
                ray: [17, 28, 29, 30, 31, 32, 33],
                view: 0x610,
                roots: &[0x6b4],
                flags: FORCE_OPAQUE | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (23, Meaning::Instance),
                    (17, Meaning::CommittedTOrEntry),
                    (18, Meaning::HitKind),
                    (19, Meaning::BaryI),
                    (20, Meaning::BaryJ),
                    (37, Meaning::Zero),
                ],
                loads: &[
                    (0xf4c, Field::Base),
                    (0xf7c, Field::Geometry),
                    (0xfc4, Field::InstanceIndex),
                    (0xff0, Field::Base),
                    (0x103c, Field::Primitive),
                ],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // DeferredGather_Mixed (wave64, 64-bit node tests): the code of DeferredGather_Shared above,
    // offset for offset.
    Entry {
        hash: 0xc446_97c4_f620_d86e,
        stale: &[],
        sites: &[
            // As DeferredGather_Shared's site.
            Site {
                entry: 0x710,
                exit: 0xeb0,
                test: 0x988,
                bottom: None,
                ray: [17, 28, 29, 30, 31, 32, 33],
                view: 0x610,
                roots: &[0x6b4],
                flags: FORCE_OPAQUE | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (23, Meaning::Instance),
                    (17, Meaning::CommittedTOrEntry),
                    (18, Meaning::HitKind),
                    (19, Meaning::BaryI),
                    (20, Meaning::BaryJ),
                    (37, Meaning::Zero),
                ],
                loads: &[
                    (0xf4c, Field::Base),
                    (0xf7c, Field::Geometry),
                    (0xfc4, Field::InstanceIndex),
                    (0xff0, Field::Base),
                    (0x103c, Field::Primitive),
                ],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // IrradianceCache_ShadowTrace (wave32, 64-bit node test): the near query of
    // IrradianceCache_ShadowTrace_WithFar above alone. Per thread a shadow ray from the probe's
    // position towards the light; the code after the walk reads only whether the committed
    // triangle's pointer, v10, is 0.
    Entry {
        hash: 0x5f13_c955_0dc4_ab39,
        stale: &[],
        sites: &[
            // Structure view at table +0x80 (s[16:19], loaded at 0x5c); the root pointer loaded at
            // 0x17c from header +48. Entered at 0x3c8 from 0x3bc (0x3c0, which puts EXEC back, is
            // reached only by the back edge from 0xacc); leaves to 0xad0, which sets EXEC again.
            // Node test at 0x618. Instance mask: the instance's bit 30 of +48 (0x760), mask bit 6.
            // The cull multiplier at 0x8d8 is 0: no culling. A triangle is taken at 0 <= t < t max
            // (0x970, 0x988) with no opacity test (force opaque), and a commit ends the lane's walk
            // (0x990, 0xac0: accept the first hit).
            Site {
                entry: 0x3c8,
                exit: 0xad0,
                test: 0x618,
                bottom: None,
                ray: [12, 16, 41, 46, 24, 40, 23],
                view: 0x5c,
                roots: &[0x17c],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH,
                mask: 0x40,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (10, Meaning::Hit),
                ],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // TraceShadowRays_Fullres (wave64, 64-bit node test): per thread one shadow ray, for whether it
    // hits and at what t. The walk keeps a short stack in LDS and has no candidate body.
    Entry {
        hash: 0x4e81_6e1e_f600_ddcf,
        stale: &[(0x21d4, 9)],
        sites: &[
            // Structure view at table +0x60 (loaded at 0x138c); the root pointer loaded at 0x1414
            // from header +48. Entered at 0x1460 from 0x1450 (0x1458, which puts EXEC back, is
            // reached only by the back edge from 0x1c14); leaves to 0x1c18, which sets EXEC again.
            // Node test at 0x1700. Instance mask: +48 above 0x3fffffff (0x186c), mask 0xc0. The
            // cull multiplier at 0x19f8 is 1: cull back faces. A triangle is taken at 0 <= t < t
            // max (0x1aa0, 0x1ab4) with no opacity test (force opaque), and a commit ends the
            // lane's walk (0x1ac0, 0x1c08: accept the first hit). Committed: triangle pointer v9,
            // which the code after X reads only to form 0 for none, 1 for a triangle and 2 for
            // another node type; t max v8. v34 is the cap flag (all ones past 0xfffe passes, which
            // the query never has: 0). Long after X v9 is the count an atomic add gives the one
            // lane the wave picks (0x2198, 0x21b4), read back through the first lane of the same
            // lanes at 0x21d4: not the pointer (`stale`). The other zero outputs are scratch the
            // code after X writes before first-lane reads of them.
            Site {
                entry: 0x1460,
                exit: 0x1c18,
                test: 0x1700,
                bottom: None,
                ray: [8, 47, 48, 49, 50, 51, 5],
                view: 0x138c,
                roots: &[0x1414],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (9, Meaning::Hit),
                    (8, Meaning::CommittedTOrEntry),
                    (34, Meaning::Zero),
                    (5, Meaning::Zero),
                    (7, Meaning::Zero),
                    (10, Meaning::Zero),
                ],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // RaytraceShadows_Shared (wave32, 32-bit node tests: the top level walked by the whole wave
    // together, the bottom level per lane). CS_RaytraceShadows_Mixed's shadow ray (direction the
    // negated constant vector at +0x110 of the constant buffer at table +0, t min v7, which no walk
    // writes): by a uniform root constant either the first structure's query, then the second
    // structure's for the lanes it missed that the shadow test before it does not settle; or the
    // second structure's query alone. Each walk keeps the committed triangle's node pointer (0
    // before the walk) and leaves a lane at its first commit; the code after it reads the pointer
    // only to form 0 for none, 1 for a triangle and 2 for another node type, or to test it against
    // 0.
    Entry {
        hash: 0x51ad_a146_938b_49a2,
        stale: &[],
        sites: &[
            // Structure view at table +0x80 (loaded at 0x620); the root pointer loaded at 0x66c
            // from header +48 into a scalar (a root not above 0 skips the walk). Entered at 0x6c0,
            // the loop head, by falling in and by back edges from inside the walk; leaves to
            // 0x1218. Top-level node test at 0x718, bottom-level at 0xdc8. Instance mask: bit 31 of
            // +48 (0x90c), mask 0x80. The cull multiplier at 0xd40 is 0: no culling. No opaque test
            // on the triangle path: force opaque. A triangle is taken at v7 <= t < t max (0x1040,
            // 0x104c); it sets v14 to its node pointer and ends the lane's walk (0x1054). v19
            // counts iterations from 0.
            Site {
                entry: 0x6c0,
                exit: 0x1218,
                test: 0x718,
                bottom: Some(0xdc8),
                ray: [22, 4, 5, 6, 8, 9, 10],
                view: 0x620,
                roots: &[0x66c],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH,
                mask: 0x80,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 7, test: 0x1040 },
                outputs: &[
                    (14, Meaning::Hit),
                ],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
            // Structure view at table +0x20 (loaded at 0x5dc); the root pointer loaded at 0x1250
            // from header +48 into a scalar (a root not above 0 skips the walk). Entered at 0x12c0,
            // the loop head, by falling in and by back edges from inside the walk; leaves to
            // 0x1e20. Top-level node test at 0x1318, bottom-level at 0x19d0. Instance mask: bit 30
            // of +48 (0x150c), mask 0x40. The cull multiplier at 0x1948 is 1: cull back faces. No
            // opaque test on the triangle path: force opaque. A triangle is taken at v7 <= t < t
            // max (0x1c48, 0x1c54); it sets v13 to its node pointer and ends the lane's walk
            // (0x1c5c). v18 counts iterations from 0.
            Site {
                entry: 0x12c0,
                exit: 0x1e20,
                test: 0x1318,
                bottom: Some(0x19d0),
                ray: [11, 4, 5, 6, 8, 9, 10],
                view: 0x5dc,
                roots: &[0x1250],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0x40,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 7, test: 0x1c48 },
                outputs: &[
                    (13, Meaning::Hit),
                ],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
            // Structure view at table +0x20 (loaded at 0x5dc); the root pointer loaded at 0x1efc
            // from header +48 into a scalar (a root not above 0 skips the walk). Entered at 0x1f70,
            // the loop head, by falling in and by back edges from inside the walk; leaves to
            // 0x2ad0. Top-level node test at 0x1fc8, bottom-level at 0x2680. Instance mask: bit 30
            // of +48 (0x21bc), mask 0x40. The cull multiplier at 0x25f8 is 1: cull back faces. No
            // opaque test on the triangle path: force opaque. A triangle is taken at v7 <= t < t
            // max (0x28f8, 0x2904); it sets v12 to its node pointer and ends the lane's walk
            // (0x290c). v18 counts iterations from 0.
            Site {
                entry: 0x1f70,
                exit: 0x2ad0,
                test: 0x1fc8,
                bottom: Some(0x2680),
                ray: [11, 4, 5, 6, 8, 9, 10],
                view: 0x5dc,
                roots: &[0x1efc],
                flags: FORCE_OPAQUE | ACCEPT_FIRST_HIT_AND_END_SEARCH | CULL_BACK_FACING_TRIANGLES,
                mask: 0x40,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 7, test: 0x28f8 },
                outputs: &[
                    (12, Meaning::Hit),
                ],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // A wave32 gather with DeferredGather_Shared's walk (64-bit node test, a short stack in LDS, no
    // candidate body): per thread one ray for its nearest hit.
    Entry {
        hash: 0x645f_9200_02a6_a43f,
        stale: &[],
        sites: &[
            // The view at table +0x20, loaded at 0x610; the root pointer at 0x6b4 from header +48.
            // Entered at 0x708 from 0x6fc (0x700, which puts EXEC back, is reached only by the back
            // edge from 0xea4); leaves to 0xea8, which sets EXEC again. Node test at 0x984.
            // Instance mask: +48 above 0x3fffffff (0xaec), mask 0xc0. The cull multiplier at 0xc5c
            // is 1: cull back faces. A triangle is committed at 0 <= t < t max (0xcfc, 0xd0c) with
            // no opacity test (force opaque), and the walk goes on for a nearer one. Committed:
            // triangle pointer v21, instance pointer v22, t max v17, hit kind v18, barycentrics v19
            // and v20. v37 is the cap flag: all ones where the walk's passes reach the count the
            // constant buffer gives (0x8c8), which the query, with no passes, never does: 0. After
            // X the committed pointers give the instance's +60 and +112 and the triangle's +48 and
            // primitive index.
            Site {
                entry: 0x708,
                exit: 0xea8,
                test: 0x984,
                bottom: None,
                ray: [17, 28, 29, 30, 31, 32, 33],
                view: 0x610,
                roots: &[0x6b4],
                flags: FORCE_OPAQUE | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (21, Meaning::Hit),
                    (22, Meaning::Instance),
                    (17, Meaning::CommittedTOrEntry),
                    (18, Meaning::HitKind),
                    (19, Meaning::BaryI),
                    (20, Meaning::BaryJ),
                    (37, Meaning::Zero),
                ],
                loads: &[
                    (0xf44, Field::Base),
                    (0xf74, Field::Geometry),
                    (0xfbc, Field::InstanceIndex),
                    (0xfe8, Field::Base),
                    (0x1034, Field::Primitive),
                ],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // A wave32 compute program with 32-bit node tests (the top level walked by the whole wave
    // together, the bottom level per lane): per thread eight rays, one a pass of the loop from
    // 0x150 to 0xff8, each for its nearest hit's t and hit kind.
    Entry {
        hash: 0x0273_7aba_304c_298a,
        stale: &[],
        sites: &[
            // Structure view at table +0 (s[16:19], loaded at 0x98); the root pointer loaded at
            // 0x374 from header +48 into a scalar (a root not above 0 skips the walk). Entered at
            // 0x3f8, the loop head, by falling in and by back edges from inside the walk; leaves to
            // 0xfc0. Top-level node test at 0x450, bottom-level at 0xb08. Instance mask: +48
            // against 0xd5000000 (0x644): 0xd5. The cull multiplier at 0xa78 is 0: no culling. No
            // opaque test on the triangle path: force opaque. A triangle is taken at v26 <= t < t
            // max (0xda4, 0xdac); it sets v28 to its node pointer (0 before the walk), v25 to t and
            // v18 to the hit kind, and the walk goes on for a nearer one. v33 counts iterations
            // from 0.
            Site {
                entry: 0x3f8,
                exit: 0xfc0,
                test: 0x450,
                bottom: Some(0xb08),
                ray: [25, 24, 23, 22, 37, 36, 35],
                view: 0x98,
                roots: &[0x374],
                flags: FORCE_OPAQUE,
                mask: 0xd5,
                mask_from: None,
                heap: false,
                tmin: Tmin::Reg { reg: 26, test: 0xda4 },
                outputs: &[
                    (28, Meaning::Hit),
                    (25, Meaning::CommittedTOrEntry),
                    (18, Meaning::HitKind),
                    (33, Meaning::Zero),
                ],
                loads: &[],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // A wave32 gather with 32-bit node tests (the top level walked by the whole wave together, the
    // bottom level per lane) and no candidate body: per thread one ray for its nearest hit, as
    // DeferredGather_Shared's.
    Entry {
        hash: 0x47c4_6db3_87f3_0d7e,
        stale: &[],
        sites: &[
            // Structure view at table +0x20 (s[12:15], loaded at 0x608); the root pointer loaded at
            // 0x664 from header +48 into a scalar (a root not above 0 skips the walk). Entered at
            // 0x6f8, the loop head, by falling in and by back edges from inside the walk; leaves to
            // 0x1290. Top-level node test at 0x750, bottom-level at 0xdf8. Instance mask: +48 above
            // 0x3fffffff (0x948), mask 0xc0. The cull multiplier at 0xd6c is 1: cull back faces. No
            // opaque test on the triangle path: force opaque. A triangle is committed at 0 <= t < t
            // max (0x1054, 0x105c), and the walk goes on for a nearer one. Committed: triangle
            // pointer v19, instance pointer v22 (from the scalar the top level keeps it in), t max
            // v12, hit kind v15, barycentrics v14 and v16. v20 counts iterations from 0; the code
            // after X compares it with a count the constant buffer gives (0x129c). After X the
            // committed pointers give the instance's +60 and +112 and the triangle's +48 and
            // primitive index.
            Site {
                entry: 0x6f8,
                exit: 0x1290,
                test: 0x750,
                bottom: Some(0xdf8),
                ray: [12, 21, 23, 24, 2, 4, 3],
                view: 0x608,
                roots: &[0x664],
                flags: FORCE_OPAQUE | CULL_BACK_FACING_TRIANGLES,
                mask: 0xc0,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (19, Meaning::Hit),
                    (22, Meaning::Instance),
                    (12, Meaning::CommittedTOrEntry),
                    (15, Meaning::HitKind),
                    (14, Meaning::BaryI),
                    (16, Meaning::BaryJ),
                    (20, Meaning::Zero),
                ],
                loads: &[
                    (0x1334, Field::Base),
                    (0x1364, Field::Geometry),
                    (0x13ac, Field::InstanceIndex),
                    (0x13d0, Field::Base),
                    (0x1420, Field::Primitive),
                ],
                body: None,
                uniform: &[],
                pair: None,
            },
        ],
    },
    // ScreenProbes_TraceRays_BVH_Shared_ShaderBin (wave64, 64-bit node tests; each walk keeps a
    // short stack in LDS and stops at the pass count the constant buffer gives at +0x78, s68 read
    // at 0x5a4). Three walks. The first is the probe ray for its nearest hit, from the position
    // moved a ten-thousandth of the direction along it, t max v25 (10000 where it is negative,
    // 0x780), over the view at table +0x20: back faces culled, instance mask 0xda, with a candidate
    // body that reads the record of the instance's contribution plus the geometry index and by its
    // flags commits the candidate or only notes it (its t and the instance's id) in registers of
    // its own, which the code after X compares with the committed t. The other two walk the view at
    // table +0x80 (s[32:35], loaded at 0x108) from the unmoved position with t max 10000, and a
    // lane runs one of them (the second under the lanes saved at 0x1598, the third under the
    // others, 0x1ec0; each also behind a scalar branch, 0x15b0 and 0x1f04): instance mask 0xff, no
    // culling, force non-opaque, and a body inside one block that keeps the nearest front face's t
    // and commits a back face. Nothing reads structure memory after their exits.
    Entry {
        hash: 0x0f93_82de_7390_1605,
        stale: &[],
        sites: &[
            // Site 1: the view at table +0x20 (s[0:3], loaded at 0x744); the root pointer loaded at
            // 0x7ec from header +48 (a root not above 0 ends the walk at once, 0x874). Entered at
            // 0x868 from 0x858 (0x860, which puts EXEC back, is reached only by the back edge from
            // 0x12ec); leaves to 0x12f0, which sets EXEC again. Node test at 0xad0. Instance mask:
            // +48 and 0xda000000 (0xc14), mask 0xda (the compare with 0x3fffffff at 0xc6c is of
            // +56, not the mask). The cull multiplier at 0xd90 is 1: cull back faces. A triangle is
            // a candidate at 0 <= t < t max (0xe24, 0xe34); a commit does not end the walk (the
            // state stays 3, 0x12d4). A non-opaque one (the opacity test at 0xe9c) runs the body
            // from 0xea8 to the select at 0x117c, which commits where v62 is all ones: only where
            // the record's bits 0x1000, 0x800, 0x3c000 and bit 9 are all clear (0xff4). Otherwise
            // the body notes the candidate in its own registers (v16 and v20, v38 and v40, v29 and
            // v30, v22, set before E), which are not outputs. It has no first-lane read. Committed:
            // triangle pointer v28, instance pointer v32, t max v25, hit kind v26, barycentrics v27
            // and v31; v44 is the cap flag (all ones where the passes reach the count, 0xa4c, which
            // the query, with no passes, never does: 0). The candidate: t v46, kind v56, pointers
            // v17 and v18, barycentrics v54 and v55 (the test's I and J over the denominator, 0xe7c
            // and 0xe60). The body's loads: instance +52 (0xedc), +60 (0xf08) and triangle +48
            // (0xf38); instance +48 (0xfd4, 0x111c); instance +60 (0x1054) and the primitive index
            // (0x10a0). After X the committed pointers give the instance's +52, +60 and +112 and
            // the triangle's +48 and primitive index.
            Site {
                entry: 0x868,
                exit: 0x12f0,
                test: 0xad0,
                bottom: None,
                ray: [25, 23, 24, 37, 39, 41, 42],
                view: 0x744,
                roots: &[0x7ec],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0xda,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (28, Meaning::Hit),
                    (32, Meaning::Instance),
                    (25, Meaning::CommittedTOrEntry),
                    (26, Meaning::HitKind),
                    (27, Meaning::BaryI),
                    (31, Meaning::BaryJ),
                    (44, Meaning::Zero),
                ],
                loads: &[
                    (0x13a0, Field::Contribution),
                    (0x13cc, Field::Base),
                    (0x13fc, Field::Geometry),
                    (0x1448, Field::Base),
                    (0x1478, Field::Geometry),
                    (0x14cc, Field::InstanceIndex),
                    (0x14f8, Field::Base),
                    (0x153c, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0xea8,
                    j: 0x117c,
                    decision: 62,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(46, Meaning::T), (56, Meaning::HitKind), (17, Meaning::Hit), (18, Meaning::Instance), (54, Meaning::BaryI), (55, Meaning::BaryJ)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0xedc, Field::Contribution),
                        (0xf08, Field::Base),
                        (0xf38, Field::Geometry),
                        (0xfd4, Field::InstanceId),
                        (0x1054, Field::Base),
                        (0x10a0, Field::Primitive),
                        (0x111c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: the view at table +0x80 (s[32:35], loaded at 0x108; its base taken at
            // 0x15b4); the root pointer loaded at 0x15e4. Entered at 0x1678 from 0x1668 (0x1670
            // only by the back edge from 0x1dfc); leaves to 0x1e00, which puts EXEC back. Node test
            // at 0x18ec. Instance mask: any bit of +48's top byte (0x1a2c): 0xff. The cull
            // multiplier at 0x1b98 is 0: no culling. The opacity bits are the constant 2 (0x1b9c),
            // so the opacity test at 0x1c78 takes every triangle: force non-opaque. A triangle is
            // taken at 0 <= t < t max (0x1c2c, 0x1c3c). The non-opaque path is code inside one
            // block: it keeps the nearest front face's t in v25 (0x1cac) and commits a back face.
            // The body runs from 0x1c9c to the select at 0x1cb0, which takes the candidate's
            // triangle pointer where the hit kind v47 is not 0xfe. Before the body the walk has the
            // kind from the denominator's sign in v47 (0x1c94) and the instance's counter-clockwise
            // bit in v49 (0x1c8c), which the body XORs together (0x1ca0). Committed: triangle
            // pointer v28, t max v24, cap flag v46 (0x1860). The candidate: t v43, the kind v47,
            // the bit v49 (0: the query's front face holds the instance's winding), triangle
            // pointer v26. Nothing reads structure memory outside the walk but the root.
            Site {
                entry: 0x1678,
                exit: 0x1e00,
                test: 0x18ec,
                bottom: None,
                ray: [24, 31, 33, 40, 30, 32, 35],
                view: 0x108,
                roots: &[0x15e4],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (28, Meaning::Hit),
                    (24, Meaning::CommittedTOrEntry),
                    (46, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x1c9c,
                    j: 0x1cb0,
                    decision: 47,
                    commit: Commit::Ne(0xfe),
                    candidates: &[(43, Meaning::T), (47, Meaning::HitKind), (49, Meaning::Zero), (26, Meaning::Hit)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 3: the view of site 2 again (its base taken at 0x1f08), on the lanes site 2 did
            // not run; the root pointer loaded at 0x1f34. Entered at 0x1fc8 from 0x1fb8 (0x1fc0
            // only by the back edge from 0x274c); leaves to 0x2750, which puts EXEC back. Node test
            // at 0x223c. Mask 0xff (0x237c); no culling (0x24e8); force non-opaque (0x24ec; the
            // opacity test at 0x25c8 takes every triangle). A triangle is taken at 0 <= t < t max
            // (0x257c, 0x258c). As site 2: the body, from 0x25ec to the select at 0x2600, keeps the
            // nearest front face's t in v27 (0x25fc) and commits where the hit kind v49 is not
            // 0xfe, a back face; it XORs the instance's counter-clockwise bit v51 (0x25dc) into the
            // kind from the denominator's sign (0x25e4, 0x25f0). Committed: triangle pointer v30, t
            // max v26, cap flag v48 (0x21b0). The candidate: t v45, the kind v49, the bit v51 (0),
            // triangle pointer v28. Nothing reads structure memory outside the walk but the root.
            Site {
                entry: 0x1fc8,
                exit: 0x2750,
                test: 0x223c,
                bottom: None,
                ray: [26, 33, 35, 42, 32, 34, 37],
                view: 0x108,
                roots: &[0x1f34],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (30, Meaning::Hit),
                    (26, Meaning::CommittedTOrEntry),
                    (48, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x25ec,
                    j: 0x2600,
                    decision: 49,
                    commit: Commit::Ne(0xfe),
                    candidates: &[(45, Meaning::T), (49, Meaning::HitKind), (51, Meaning::Zero), (28, Meaning::Hit)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
    // ScreenProbes_TraceRays_RayBinning_BVH_Mixed (wave32, 64-bit node tests; each walk keeps a
    // short stack in LDS and stops at the pass count the constant buffer gives at +0x78, s32 read
    // at 0x60c). Three walks, as ScreenProbes_TraceRays_BVH_Shared_ShaderBin's. The first is the
    // probe ray for its nearest hit, from the position moved a ten-thousandth of the direction
    // along it, t max v27 (10000 where it is negative, 0x860), over the view at table +0x60: back
    // faces culled, instance mask 0xda, with a candidate body that reads the record of the
    // instance's contribution plus the geometry index and by its flags commits the candidate or
    // only notes it (its t and the instance's id) in registers of its own, which the code after X
    // compares with the committed t. The other two walk the view at table +0xc0 (s[20:23], loaded
    // at 0x1714) from the unmoved position with t max 10000, and a lane runs one of them (the
    // second under the lanes saved at 0x173c, the third under the others, 0x2100): instance mask
    // 0xff, no culling, force non-opaque, and a body inside one block that keeps the nearest front
    // face's t and commits a back face. Nothing reads structure memory after their exits.
    Entry {
        hash: 0x9ac4_b1d1_24bf_5473,
        stale: &[],
        sites: &[
            // Site 1: the view at table +0x60 (s[0:3], loaded at 0x7b4); the root pointer loaded at
            // 0x84c from header +48 (a root not above 0 ends the walk at once). Entered at 0x8d0
            // from 0x8c4 (0x8c8, which puts EXEC back, is reached only by the back edge from
            // 0x142c); leaves to 0x1430, which sets EXEC again. Node test at 0xb7c. Instance mask:
            // +48 and 0xda000000 (0xce4), mask 0xda (the compare with 0x3fffffff at 0xd3c is of
            // +56, not the mask). The cull multiplier at 0xe68 is 1: cull back faces. A triangle is
            // a candidate at 0 <= t < t max (0xf04, 0xf14); a commit does not end the walk (the
            // state stays 3, 0x1414). A non-opaque one (the opacity test at 0xf84) runs the body
            // from 0xf90 to the select at 0x128c, which commits where v65 is all ones: only where
            // the record's bits 0x1000, 0x800, 0x3c000 and bit 9 are all clear (0x10f4). Otherwise
            // the body notes the candidate in its own registers (v20 and v25, v21 and v19, v31 and
            // v30, v22, set before E), which are not outputs. It has no first-lane read. Committed:
            // triangle pointer v33, instance pointer v34, t max v27, hit kind v32, barycentrics v28
            // and v29; v46 is the cap flag (all ones where the passes reach the count, 0xac8, which
            // the query, with no passes, never does: 0). The candidate: t v48, kind v58, pointers
            // v18 and v24, barycentrics v56 and v57 (the test's I and J over the denominator, 0xf60
            // and 0xf40). The body's loads: instance +52 (0xfcc), +60 (0xff8) and triangle +48
            // (0x102c); instance +48 (0x10d0, 0x122c); instance +60 (0x1154) and the primitive
            // index (0x11b0). After X the committed pointers give the instance's +52, +60 and +112
            // and the triangle's +48 and primitive index.
            Site {
                entry: 0x8d0,
                exit: 0x1430,
                test: 0xb7c,
                bottom: None,
                ray: [27, 36, 38, 45, 26, 35, 39],
                view: 0x7b4,
                roots: &[0x84c],
                flags: CULL_BACK_FACING_TRIANGLES,
                mask: 0xda,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (33, Meaning::Hit),
                    (34, Meaning::Instance),
                    (27, Meaning::CommittedTOrEntry),
                    (32, Meaning::HitKind),
                    (28, Meaning::BaryI),
                    (29, Meaning::BaryJ),
                    (46, Meaning::Zero),
                ],
                loads: &[
                    (0x1508, Field::Contribution),
                    (0x1534, Field::Base),
                    (0x1568, Field::Geometry),
                    (0x15b8, Field::Base),
                    (0x15ec, Field::Geometry),
                    (0x1648, Field::InstanceIndex),
                    (0x167c, Field::Base),
                    (0x16c8, Field::Primitive),
                ],
                body: Some(Body {
                    c: 0xf90,
                    j: 0x128c,
                    decision: 65,
                    commit: Commit::Eq(0xffff_ffff),
                    candidates: &[(48, Meaning::T), (58, Meaning::HitKind), (18, Meaning::Hit), (24, Meaning::Instance), (56, Meaning::BaryI), (57, Meaning::BaryJ)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                        (0xfcc, Field::Contribution),
                        (0xff8, Field::Base),
                        (0x102c, Field::Geometry),
                        (0x10d0, Field::InstanceId),
                        (0x1154, Field::Base),
                        (0x11b0, Field::Primitive),
                        (0x122c, Field::InstanceId),
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 2: the view at table +0xc0 (s[20:23], loaded at 0x1714; its base taken at
            // 0x175c); the root pointer loaded at 0x1790. Entered at 0x1818 from 0x180c (0x1810
            // only by the back edge from 0x202c); leaves to 0x2030, which puts EXEC back. Node test
            // at 0x1ab8. Instance mask: any bit of +48's top byte (0x1c1c): 0xff. The cull
            // multiplier at 0x1d98 is 0: no culling. The opacity bits are the constant 2 (0x1d9c),
            // so the opacity test at 0x1e80 takes every triangle: force non-opaque. A triangle is
            // taken at 0 <= t < t max (0x1e34, 0x1e44). The non-opaque path is code inside one
            // block: it keeps the nearest front face's t in v27 (0x1ec0) and commits a back face.
            // The body runs from 0x1eac to the select at 0x1ec8, which takes the candidate's
            // triangle pointer where the hit kind v49 is not 0xfe. Before the body the walk has the
            // kind from the denominator's sign in v49 (0x1ea0) and the instance's counter-clockwise
            // bit in v51 (0x1e98), which the body XORs together (0x1eb0). Committed: triangle
            // pointer v30, t max v26, cap flag v48 (0x1a10). The candidate: t v45, the kind v49,
            // the bit v51 (0: the query's front face holds the instance's winding), triangle
            // pointer v28. Nothing reads structure memory outside the walk but the root.
            Site {
                entry: 0x1818,
                exit: 0x2030,
                test: 0x1ab8,
                bottom: None,
                ray: [26, 33, 35, 42, 32, 34, 37],
                view: 0x1714,
                roots: &[0x1790],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (30, Meaning::Hit),
                    (26, Meaning::CommittedTOrEntry),
                    (48, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x1eac,
                    j: 0x1ec8,
                    decision: 49,
                    commit: Commit::Ne(0xfe),
                    candidates: &[(45, Meaning::T), (49, Meaning::HitKind), (51, Meaning::Zero), (28, Meaning::Hit)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                    ],
                }),
                uniform: &[],
                pair: None,
            },
            // Site 3: the view of site 2 again (its base taken at 0x214c), on the lanes site 2 did
            // not run; the root pointer loaded at 0x2178. Entered at 0x2200 from 0x21f4 (0x21f8
            // only by the back edge from 0x297c); leaves to 0x2980, which puts EXEC back. Node test
            // at 0x246c. Mask 0xff (0x25ac); no culling (0x2714); force non-opaque (0x2718; the
            // opacity test at 0x27f8 takes every triangle). A triangle is taken at 0 <= t < t max
            // (0x27ac, 0x27bc). As site 2: the body, from 0x281c to the select at 0x2830, keeps the
            // nearest front face's t in v29 (0x282c) and commits where the hit kind v51 is not
            // 0xfe, a back face; it XORs the instance's counter-clockwise bit v53 (0x280c) into the
            // kind from the denominator's sign (0x2814, 0x2820). Committed: triangle pointer v32, t
            // max v28, cap flag v50 (0x23e4). The candidate: t v47, the kind v51, the bit v53 (0),
            // triangle pointer v30. Nothing reads structure memory outside the walk but the root.
            Site {
                entry: 0x2200,
                exit: 0x2980,
                test: 0x246c,
                bottom: None,
                ray: [28, 35, 37, 44, 34, 36, 39],
                view: 0x1714,
                roots: &[0x2178],
                flags: FORCE_NON_OPAQUE,
                mask: 0xff,
                mask_from: None,
                heap: false,
                tmin: Tmin::Const(0.0),
                outputs: &[
                    (32, Meaning::Hit),
                    (28, Meaning::CommittedTOrEntry),
                    (50, Meaning::Zero),
                ],
                loads: &[],
                body: Some(Body {
                    c: 0x281c,
                    j: 0x2830,
                    decision: 51,
                    commit: Commit::Ne(0xfe),
                    candidates: &[(47, Meaning::T), (51, Meaning::HitKind), (53, Meaning::Zero), (30, Meaning::Hit)],
                    scalars: &[],
                    own: false,
                    committed: &[],
                    loads: &[
                    ],
                }),
                uniform: &[],
                pair: None,
            },
        ],
    },
]

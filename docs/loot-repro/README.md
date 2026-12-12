# LOOT parity reproducers (black-box, 2026-12-11)

Small cases where Hearth's sort differs from libloot 0.29.8. Found with a
scratch differential harness (libloot called as a separate program, its
trace log read as output). No libloot code was read or copied.

## overlap-minimal (5 plugins, Skyrim SE)

Plugins (current order P5, P20, P11, P1, P21; all non-masters):
- P5.esp, P11.esp: no records.
- P20.esp: master P11.esp; overrides Skyrim.esm 0x808.
- P1.esp: overrides Skyrim.esm 0x803, 0x807, 0x808, 0x80A.
- P21.esp: master P5.esp; no records.

Masterlist A (edge missing in libloot):
    groups: [default, gamma (after default)]; P5 and P11 in gamma.
Masterlist B (edge present):
    groups: [default, gamma, delta (both after default)];
    P11 in gamma, P5 in delta.

libloot runs the same group-edge cycle checks in both (P20->P11, P21->P11,
P21->P5 rejected), only in a different order. With A it never considers
the overlap edge P1 -> P20 (no add, no "cycle" skip); with B it adds it.
The graphs relate P1 and P20 identically (P1 -> P11 -> P20 in both). The
difference follows the order of libloot's earlier internal path searches,
which its documentation does not describe. Hearth adds the edge in both.

## overlap-skip-500516

The 9-plugin case the minimal one was shrunk from (masterlist inside).

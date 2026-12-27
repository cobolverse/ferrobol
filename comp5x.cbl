       IDENTIFICATION DIVISION.
       PROGRAM-ID. COMP5X.
      * COMP-5 holds what its bytes hold; COMP-X is unsigned big-endian
      * binary sized in bytes; a group ending in OCCURS DEPENDING ON moves
      * as long as its table is now (issue 27: N09, N14, D12).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A PIC 9(4) COMP-5 VALUE 9999.
       01 E PIC 9(6).
       01 X PIC X(2) COMP-X.
       01 G REDEFINES X.
          05 B PIC X COMP-X OCCURS 2.
       01 F PIC 9(5).
       01 N PIC 9 VALUE 5.
       01 T.
          05 TE PIC X OCCURS 1 TO 5 TIMES DEPENDING ON N.
       01 Y PIC X(7).
       PROCEDURE DIVISION.
           ADD 50001 TO A.
           MOVE A TO E. DISPLAY E.
           MOVE 513 TO X.
           MOVE B(1) TO F. DISPLAY F.
           MOVE B(2) TO F. DISPLAY F.
           MOVE 65535 TO X.
           MOVE X TO F. DISPLAY F.
           MOVE "ABCDE" TO T.
           MOVE 2 TO N.
           MOVE T TO Y.
           DISPLAY "[" Y "]".
           STOP RUN.

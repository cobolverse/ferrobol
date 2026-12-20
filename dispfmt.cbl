       IDENTIFICATION DIVISION.
       PROGRAM-ID. DISPFMT.
      * DISPLAY formatting (cobolverse/ferrobol#3): a signed field shows its
      * sign, + included; an alphanumeric field shows every character,
      * trailing spaces too.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 E        PIC S9(3) VALUE 12.
       01 N        PIC S9(3) VALUE -12.
       01 Z        PIC S9(3)V99 VALUE 0.
       01 U        PIC 9(3) VALUE 12.
       01 T        PIC X(5) VALUE "AB".
       01 TBL.
           05 TT   PIC X(4) OCCURS 2.
           05 TS   PIC S9(2) OCCURS 2.
       01 I        PIC 9 VALUE 1.
       PROCEDURE DIVISION.
           DISPLAY E
           DISPLAY N
           DISPLAY Z
           DISPLAY U
           DISPLAY T "|"
           DISPLAY "[" T "]"
           MOVE "x" TO TT(I)
           MOVE 7 TO TS(I)
           DISPLAY "[" TT(I) "]" TS(I)
           STOP RUN.

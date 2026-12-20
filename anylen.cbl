       IDENTIFICATION DIVISION.
       PROGRAM-ID. ANYLEN.
      * LINKAGE items declared PIC X ANY LENGTH take the length of the
      * argument they are called with.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 SHORT-S PIC X(4) VALUE "ab".
       01 LONG-S  PIC X(12) VALUE "hello world".
       01 OUT-N   PIC 9(3).
       PROCEDURE DIVISION.
       MAIN.
           CALL 'SHOW4' USING SHORT-S
           MOVE "wxyz" TO SHORT-S
           CALL 'SHOW4' USING SHORT-S
           CALL 'SHOW12' USING LONG-S OUT-N
           DISPLAY "LENGTH=" OUT-N
           DISPLAY "[" LONG-S "]"
           STOP RUN.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. SHOW4.
       DATA DIVISION.
       LINKAGE SECTION.
       01 LK-TEXT PIC X ANY LENGTH.
       PROCEDURE DIVISION USING LK-TEXT.
           DISPLAY "[" LK-TEXT "]"
           GOBACK.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. SHOW12.
       DATA DIVISION.
       LINKAGE SECTION.
       01 LK-TEXT PIC X ANY LENGTH.
       01 LK-LEN  PIC 9(3).
       PROCEDURE DIVISION USING LK-TEXT LK-LEN.
           DISPLAY "[" LK-TEXT "]"
           COMPUTE LK-LEN = FUNCTION LENGTH(LK-TEXT)
           MOVE "changed by callee" TO LK-TEXT
           GOBACK.

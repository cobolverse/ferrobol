       IDENTIFICATION DIVISION.
       PROGRAM-ID. FNANY.
      * Intrinsic functions outside COMPUTE: as a MOVE source, in DISPLAY,
      * STRING, conditions and loop conditions, and as CALL arguments;
      * TRIM / UPPER-CASE / LOWER-CASE, STORED-CHAR-LENGTH, MOD, REM, ABS.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 NAME     PIC X(16) VALUE "  Ada Lovelace".
       01 CITY     PIC X(10) VALUE "London".
       01 OUT      PIC X(30).
       01 SHORT    PIC X(8).
       01 N        PIC S9(5).
       01 I        PIC 9(3).
       01 NEG5     PIC S9 VALUE -5.
       01 TBL.
          05 WORD  PIC X(6) OCCURS 3 TIMES.
       PROCEDURE DIVISION.
       MAIN.
           DISPLAY "[" FUNCTION TRIM(NAME) "]"
           DISPLAY "[" FUNCTION TRIM(NAME LEADING) "]"
           DISPLAY "[" FUNCTION TRIM(NAME TRAILING) "]"
           DISPLAY "[" FUNCTION UPPER-CASE(CITY) "]"
           DISPLAY "[" FUNCTION LOWER-CASE(FUNCTION TRIM(NAME)) "]"
           MOVE FUNCTION TRIM(NAME) TO SHORT
           DISPLAY "[" SHORT "]"
           MOVE FUNCTION UPPER-CASE("mixed Case") TO SHORT
           DISPLAY "[" SHORT "]"
           STRING FUNCTION TRIM(CITY) ", " FUNCTION TRIM(NAME) "!"
               DELIMITED BY SIZE INTO OUT
           DISPLAY "[" OUT "]"
           MOVE "ab" TO WORD(1)
           MOVE "  cd" TO WORD(2)
           MOVE "efg" TO WORD(3)
           MOVE SPACES TO OUT
           STRING FUNCTION TRIM(WORD(2)) "/" FUNCTION TRIM(WORD(3))
               INTO OUT
           DISPLAY "[" OUT "]"
           IF FUNCTION TRIM(NAME) = "Ada Lovelace"
               DISPLAY "trimmed name matches"
           END-IF
           IF FUNCTION UPPER-CASE(CITY) NOT = CITY
               DISPLAY "case differs"
           END-IF
           MOVE FUNCTION STORED-CHAR-LENGTH(NAME) TO N
           DISPLAY "stored length " N
           COMPUTE N = FUNCTION LENGTH(FUNCTION TRIM(NAME))
           DISPLAY "trimmed length " N
           MOVE FUNCTION LENGTH(CITY) TO N
           DISPLAY "LENGTH " N
           MOVE FUNCTION MOD(17, 5) TO N
           DISPLAY "MOD(17,5) " N
           MOVE FUNCTION MOD(-17, 5) TO N
           DISPLAY "MOD(-17,5) " N
           MOVE FUNCTION REM(-17, 5) TO N
           DISPLAY "REM(-17,5) " N
           COMPUTE N = FUNCTION MOD(17, NEG5)
           DISPLAY "MOD(17,-5) " N
           MOVE FUNCTION ABS(-42) TO N
           DISPLAY "ABS(-42) " N
           MOVE FUNCTION MAX(3, 9, 4) TO N
           DISPLAY "MAX " N
           PERFORM VARYING I FROM 1 BY 1
                   UNTIL FUNCTION MOD(I, 4) = 0
               DISPLAY "I=" I
           END-PERFORM
           MOVE 10 TO I
           PERFORM UNTIL FUNCTION MOD(I, 7) = 0
               ADD 1 TO I
           END-PERFORM
           DISPLAY "first multiple of 7 from 10: " I
           STOP RUN.
